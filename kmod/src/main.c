// vdsusb: lets Sony's virtual USB storage driver (SceUsbstorVStorDriver)
// expose a whole storage device instead of only an image file.
//
// sceUsbstorVStorSetImgFilePath only accepts images under "ux0:/umass/".
// The driver checks that one character at a time, as a run of Thumb
// `cmp r3, #c` and `bne` pairs. Zeroing that run turns it into no-ops, so
// the app can pass an sdstor0 block device such as the memory card's user
// partition. Nothing else in the driver changes, and stopping the module
// puts the bytes back.
//
// The check sits at the same place on firmware 3.60 to 3.74. The app checks
// the real firmware version before loading this module, and the module
// itself patches nothing unless the bytes there still compare against
// "ux0:/umass/", so an unknown driver build is left alone.
//
// It also gives the app one syscall, vdsusbListMounts, which copies out the
// kernel's mount table: each mount's ID, name and block devices. The app
// decides from that which card backs the device it hands over, and refuses
// when it can't tell. The module itself decides nothing.
//
// It also cleans up when the app can't. The app tells it when a session
// begins (vdsusbBegin), when the card is exposed (vdsusbExposed) and when
// the session ends (vdsusbEnd). If the app's process exits or is killed
// mid-session, the module stops USB storage, mounts the device again and
// drops its patch. Before the Vita suspends, it stops USB storage and
// marks the session as ended by sleep (vdsusbEnded); the app mounts the
// device again when it resumes. The handlers only change plain flags with
// atomics, so they never wait on a lock a dead thread may hold.

#include <psp2kern/kernel/cpu.h>
#include <psp2kern/kernel/iofilemgr.h>
#include <psp2kern/kernel/modulemgr.h>
#include <psp2kern/kernel/proc_event.h>
#include <psp2kern/kernel/suspend.h>
#include <psp2kern/kernel/threadmgr/misc.h>
#include <psp2kern/kernel/sysmem/data_transfers.h>
#include <psp2kern/kernel/threadmgr/mutex.h>
#include <stdint.h>
#include <taihen.h>

// From taiHEN's module utilities (taihenModuleUtils_stub), which resolve a
// module's segment address the same way on every supported firmware.
int module_get_offset(SceUID pid, SceUID modid, int segidx, uint32_t offset, uintptr_t *addr);
int module_get_export_func(SceUID pid, const char *modname, uint32_t libnid, uint32_t funcnid, uintptr_t *func);
// SceKernelSuspendForDriver (0xDD61D621), as current vita-headers declare it;
// this SDK's suspend.h has only the register call.
int ksceKernelUnregisterSysEventHandler(SceUID handler_id);

#define VSTOR_MODULE "SceUsbstorVStorDriver"
#define CHECK_SEGMENT 0
#define CHECK_OFFSET 0x1738
#define CHECK_SIZE 0x6E
#define CHECKED_PATH "ux0:/umass/"
// SceUsbstorVStor's sceUsbstorVStorStop, which has no kernel export, so it
// is found by library and function NID.
#define VSTOR_LIBRARY_NID 0x17F294B9
#define VSTOR_STOP_NID 0x0FD67059
// The mount ID and permission the app's own remount uses (read-write).
#define MOUNT_READ_WRITE 2

// The layout of what the syscalls exchange with the app. Bump it whenever
// that changes (VdsMount's size, a syscall's meaning). An app finding an
// older copy still loaded from before an update refuses to use it, since a
// loaded module only goes on a restart. 1 was b79faff; 2 grew VdsMount to
// 0xBC bytes.
#define VDSUSB_ABI 2
// vdsusbListMounts with this capacity answers VDSUSB_ABI. The question
// rides on a syscall every copy since the bridge has, so asking can never
// reach an unresolved import: copies older than 2 take the negative
// capacity as too small and return ERR_TRUNCATED, before touching memory.
#define VDSUSB_VERSION_QUERY (-0x5644)

// vdsusbEnded's answers.
#define ENDED_NONE 0
#define ENDED_BY_SLEEP 1

static SceUID vstor_modid = -1;
static uintptr_t vstor_check = 0;
static int (*vstor_stop)(void) = NULL;
static SceUID proc_handler = -1;
static int sysevent_handler = -1;

// The session, as the app last reported it. Written with atomics only.
static volatile SceUID owner = -1;
static volatile int session_mount_id = 0;
static volatile int exposed = 0;
static volatile int ended = ENDED_NONE;

static SceUID patch = -1;
static const char cleared[CHECK_SIZE];
static SceUID lock = -1;

// From SceIofilemgrForDriver, as vita-headers documents them for 3.60
// (vfsGetMntList 0xC20C621C, vfsGetMntInfo 0xB987450D). Only the fields
// this module reads are named; the sizes match the firmware's.
typedef struct {
  void *mnt;
  int vsh_mount_id;
  char assign_name[0x20];
  uint32_t open_entry_count;
  int is_pfs_mount;
  void *implementation_data;
} IoMount;
_Static_assert(sizeof(IoMount) == 0x34, "SceIoMount is 0x34 bytes");

typedef struct {
  void *mnt;
  int vsh_mount_id;
  char assign_name[0x20];
  uint32_t open_entry_count;
  uint32_t state;
  uint32_t dev_minor;
  uint32_t dev_major;
  void *mount_copy;
  void *mountpoint;
  SceUID pool_uid;
  uint32_t reference_count;
  uint32_t vnode_count;
  uint8_t unused[0x4CC - 0x4C];
  char block_device_primary[0x40];
  char block_device_secondary[0x40];
} IoMountInfo;
_Static_assert(sizeof(IoMountInfo) == 0x54C, "SceIoMountInfo is 0x54C bytes");
_Static_assert(__builtin_offsetof(IoMountInfo, state) == 0x2C, "state at 0x2C");
_Static_assert(__builtin_offsetof(IoMountInfo, reference_count) == 0x44, "reference count at 0x44");
_Static_assert(__builtin_offsetof(IoMountInfo, vnode_count) == 0x48, "vnode count at 0x48");
_Static_assert(__builtin_offsetof(IoMountInfo, block_device_primary) == 0x4CC, "primary block device at 0x4CC");

int vfsGetMntList(IoMount *mounts, SceSize capacity, SceSize *count);
int vfsGetMntInfo(void *mnt, IoMountInfo *info);

// One mount as the app reads it. Every string is NUL-terminated. The
// numbers after the strings say whether a mount the app unmounted is the
// same mount still listed (same handle, perhaps still referenced) or a new
// one something else made.
typedef struct {
  int32_t mount_id;
  char name[0x20];
  char primary[0x40];
  char secondary[0x40];
  uint32_t handle;  // the kernel's SceVfsMount address
  uint32_t state;
  uint32_t open_entries;
  uint32_t refs;
  uint32_t vnodes;
  uint32_t is_pfs;
} VdsMount;
_Static_assert(sizeof(VdsMount) == 0xBC, "VdsMount is 0xBC bytes");

#define MAX_MOUNTS 64
#define ERR_TRUNCATED (-1)
#define ERR_LIST (-2)
#define ERR_INFO (-3)
#define ERR_COPY (-4)
#define ERR_LOCK (-5)

static IoMount mounts[MAX_MOUNTS];
// The layout is the documented 3.60 one. A later firmware writing a longer
// snapshot lands in the spare room instead of past the buffer, and a
// shifted layout only gives the app strings it refuses.
static union {
  IoMountInfo info;
  uint8_t room[0x1000];
} snapshot;
#define info (snapshot.info)
static VdsMount out[MAX_MOUNTS];

static void copy(char *dst, const char *src, unsigned int n) {
  unsigned int i;
  for (i = 0; i + 1 < n && src[i] != '\0'; i++) dst[i] = src[i];
  for (; i < n; i++) dst[i] = '\0';
}

static int list_mounts(VdsMount *user, int capacity) {
  SceSize count = 0;
  unsigned int i;
  if (vfsGetMntList(mounts, MAX_MOUNTS, &count) < 0) return ERR_LIST;
  // A full array may have left mounts out; the app must see all of them.
  if (count >= MAX_MOUNTS || (int)count > capacity) return ERR_TRUNCATED;
  for (i = 0; i < count; i++) {
    if (vfsGetMntInfo(mounts[i].mnt, &info) < 0) return ERR_INFO;
    out[i].mount_id = info.vsh_mount_id;
    copy(out[i].name, info.assign_name, sizeof(out[i].name));
    copy(out[i].primary, info.block_device_primary, sizeof(out[i].primary));
    copy(out[i].secondary, info.block_device_secondary, sizeof(out[i].secondary));
    out[i].handle = (uint32_t)(uintptr_t)mounts[i].mnt;
    out[i].state = info.state;
    out[i].open_entries = info.open_entry_count;
    out[i].refs = info.reference_count;
    out[i].vnodes = info.vnode_count;
    out[i].is_pfs = mounts[i].is_pfs_mount ? 1 : 0;
  }
  if (count > 0 && ksceKernelCopyToUser(user, out, count * sizeof(VdsMount)) < 0) return ERR_COPY;
  return (int)count;
}

// Syscall: copies every mount into `user`, an array of `capacity` entries,
// and returns how many there are, or a negative error.
int vdsusbListMounts(VdsMount *user, int capacity) {
  uint32_t state;
  int r;
  if (capacity == VDSUSB_VERSION_QUERY) return VDSUSB_ABI;
  ENTER_SYSCALL(state);
  if (ksceKernelLockMutex(lock, 1, NULL) < 0) {
    r = ERR_LOCK;
  } else {
    r = list_mounts(user, capacity);
    ksceKernelUnlockMutex(lock, 1);
  }
  EXIT_SYSCALL(state);
  return r;
}

static int apply_patch(void);

// Syscall: a session for the calling process begins on the device with
// `mount_id`. Puts the driver patch back if an earlier owner's exit took it
// away. 0, or a negative error.
int vdsusbBegin(int mount_id) {
  uint32_t state;
  int r;
  ENTER_SYSCALL(state);
  r = apply_patch();
  if (r >= 0) {
    __atomic_store_n(&exposed, 0, __ATOMIC_SEQ_CST);
    __atomic_store_n(&ended, ENDED_NONE, __ATOMIC_SEQ_CST);
    __atomic_store_n(&session_mount_id, mount_id, __ATOMIC_SEQ_CST);
    __atomic_store_n(&owner, ksceKernelGetProcessId(), __ATOMIC_SEQ_CST);
  }
  EXIT_SYSCALL(state);
  return r;
}

// Syscall: the card is now exposed (1), or about to be taken back (0).
int vdsusbExposed(int on) {
  uint32_t state;
  ENTER_SYSCALL(state);
  __atomic_store_n(&exposed, on ? 1 : 0, __ATOMIC_SEQ_CST);
  EXIT_SYSCALL(state);
  return 0;
}

// Syscall: whether the module ended the session itself, and why.
int vdsusbEnded(void) {
  uint32_t state;
  int r;
  ENTER_SYSCALL(state);
  r = __atomic_load_n(&ended, __ATOMIC_SEQ_CST);
  EXIT_SYSCALL(state);
  return r;
}

// Syscall: the session ended normally; nothing is left for the handlers.
int vdsusbEnd(void) {
  uint32_t state;
  ENTER_SYSCALL(state);
  __atomic_store_n(&exposed, 0, __ATOMIC_SEQ_CST);
  __atomic_store_n(&owner, -1, __ATOMIC_SEQ_CST);
  EXIT_SYSCALL(state);
  return 0;
}

// Takes the card back from the computer, once, whoever calls first.
static void stop_exposing(void) {
  if (__atomic_exchange_n(&exposed, 0, __ATOMIC_SEQ_CST) && vstor_stop) vstor_stop();
}

// The owner's process is gone: give everything back.
static int owner_gone(SceUID pid) {
  if (pid < 0 || pid != __atomic_load_n(&owner, __ATOMIC_SEQ_CST)) return 0;
  __atomic_store_n(&owner, -1, __ATOMIC_SEQ_CST);
  stop_exposing();
  // Fails harmlessly when the device is still mounted.
  ksceIoMount(__atomic_load_n(&session_mount_id, __ATOMIC_SEQ_CST), NULL, MOUNT_READ_WRITE, 0, 0, 0);
  if (patch >= 0) {
    taiInjectReleaseForKernel(patch);
    patch = -1;
  }
  return 0;
}

static int on_create(SceUID pid, SceProcEventInvokeParam2 *a, int b) {
  (void)pid, (void)a, (void)b;
  return 0;
}
static int on_exit(SceUID pid, SceProcEventInvokeParam1 *a, int b) {
  (void)a, (void)b;
  return owner_gone(pid);
}
static int on_kill(SceUID pid, SceProcEventInvokeParam1 *a, int b) {
  (void)a, (void)b;
  return owner_gone(pid);
}
static int on_stop(SceUID pid, int t, SceProcEventInvokeParam1 *a, int b) {
  (void)pid, (void)t, (void)a, (void)b;
  return 0;
}
static int on_start(SceUID pid, int t, SceProcEventInvokeParam1 *a, int b) {
  (void)pid, (void)t, (void)a, (void)b;
  return 0;
}
static int on_switch(int id, int t, SceProcEventInvokeParam2 *a, int b) {
  (void)id, (void)t, (void)a, (void)b;
  return 0;
}

static const SceProcEventHandler proc_events = {
    sizeof(SceProcEventHandler), on_create, on_exit, on_kill, on_stop, on_start, on_switch,
};

// Every suspend phase arrives with resume == 0. The first one with the card
// exposed takes it back and marks the session, so the app ends it on
// resume. Resume phases change nothing.
static int on_sysevent(int resume, int eventid, void *args, void *opt) {
  (void)eventid, (void)args, (void)opt;
  if (!resume && __atomic_load_n(&owner, __ATOMIC_SEQ_CST) >= 0 && __atomic_load_n(&exposed, __ATOMIC_SEQ_CST)) {
    stop_exposing();
    __atomic_store_n(&ended, ENDED_BY_SLEEP, __ATOMIC_SEQ_CST);
  }
  return 0;
}

// Whether the code at `p` is the path check: its `cmp r3, #imm8` halfwords
// (0x2Bxx), in order, compare against exactly CHECKED_PATH.
static int is_path_check(const uint8_t *p, unsigned int n) {
  const char *want = CHECKED_PATH;
  unsigned int i, seen = 0;
  for (i = 0; i + 1 < n; i += 2) {
    if (p[i + 1] != 0x2B) continue;
    if (want[seen] == '\0' || p[i] != (uint8_t)want[seen]) return 0;
    seen++;
  }
  return want[seen] == '\0';
}

// Clears the path check, unless it is cleared already. Refuses when the
// bytes are neither the check nor this module's own zeros.
static int apply_patch(void) {
  if (patch >= 0) return 0;
  if (!is_path_check((const uint8_t *)vstor_check, CHECK_SIZE)) return SCE_KERNEL_START_FAILED;
  patch = taiInjectDataForKernel(KERNEL_PID, vstor_modid, CHECK_SEGMENT, CHECK_OFFSET, cleared, CHECK_SIZE);
  return patch < 0 ? patch : 0;
}

static void drop_handlers(void) {
  if (proc_handler >= 0) {
    ksceKernelUnregisterProcEventHandler(proc_handler);
    proc_handler = -1;
  }
  if (sysevent_handler >= 0) {
    ksceKernelUnregisterSysEventHandler(sysevent_handler);
    sysevent_handler = -1;
  }
}

int module_start(SceSize args, void *argp) {
  tai_module_info_t tai = {0};
  uintptr_t stop = 0;
  (void)args;
  (void)argp;

  tai.size = sizeof(tai);
  if (taiGetModuleInfoForKernel(KERNEL_PID, VSTOR_MODULE, &tai) < 0)
    return SCE_KERNEL_START_FAILED;
  vstor_modid = tai.modid;
  if (module_get_offset(KERNEL_PID, tai.modid, CHECK_SEGMENT, CHECK_OFFSET, &vstor_check) < 0 || vstor_check == 0)
    return SCE_KERNEL_START_FAILED;
  if (!is_path_check((const uint8_t *)vstor_check, CHECK_SIZE))
    return SCE_KERNEL_START_FAILED;
  // Without a way to take the card back, the handlers couldn't clean up.
  if (module_get_export_func(KERNEL_PID, VSTOR_MODULE, VSTOR_LIBRARY_NID, VSTOR_STOP_NID, &stop) < 0 || stop == 0)
    return SCE_KERNEL_START_FAILED;
  vstor_stop = (int (*)(void))stop;

  lock = ksceKernelCreateMutex("vdsusb", 0, 0, NULL);
  if (lock < 0) return SCE_KERNEL_START_FAILED;
  proc_handler = ksceKernelRegisterProcEventHandler("vdsusb", &proc_events, 0);
  sysevent_handler = ksceKernelRegisterSysEventHandler("vdsusb", on_sysevent, NULL);
  if (proc_handler < 0 || sysevent_handler < 0 || apply_patch() < 0) {
    drop_handlers();
    ksceKernelDeleteMutex(lock);
    lock = -1;
    return SCE_KERNEL_START_FAILED;
  }
  return SCE_KERNEL_START_SUCCESS;
}

int module_stop(SceSize args, void *argp) {
  (void)args;
  (void)argp;
  drop_handlers();
  if (patch >= 0) {
    taiInjectReleaseForKernel(patch);
    patch = -1;
  }
  if (lock >= 0) {
    ksceKernelDeleteMutex(lock);
    lock = -1;
  }
  return SCE_KERNEL_STOP_SUCCESS;
}

int _start(SceSize args, void *argp) __attribute__((weak, alias("module_start")));
