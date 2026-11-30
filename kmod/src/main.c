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

#include <psp2kern/kernel/cpu.h>
#include <psp2kern/kernel/modulemgr.h>
#include <psp2kern/kernel/sysmem/data_transfers.h>
#include <psp2kern/kernel/threadmgr/mutex.h>
#include <stdint.h>
#include <taihen.h>

// From taiHEN's module utilities (taihenModuleUtils_stub), which resolve a
// module's segment address the same way on every supported firmware.
int module_get_offset(SceUID pid, SceUID modid, int segidx, uint32_t offset, uintptr_t *addr);

#define VSTOR_MODULE "SceUsbstorVStorDriver"
#define CHECK_SEGMENT 0
#define CHECK_OFFSET 0x1738
#define CHECK_SIZE 0x6E
#define CHECKED_PATH "ux0:/umass/"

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
  uint8_t unused[0x4CC - 0x28];
  char block_device_primary[0x40];
  char block_device_secondary[0x40];
} IoMountInfo;
_Static_assert(sizeof(IoMountInfo) == 0x54C, "SceIoMountInfo is 0x54C bytes");
_Static_assert(__builtin_offsetof(IoMountInfo, block_device_primary) == 0x4CC, "primary block device at 0x4CC");

int vfsGetMntList(IoMount *mounts, SceSize capacity, SceSize *count);
int vfsGetMntInfo(void *mnt, IoMountInfo *info);

// One mount as the app reads it. Every string is NUL-terminated.
typedef struct {
  int32_t mount_id;
  char name[0x20];
  char primary[0x40];
  char secondary[0x40];
} VdsMount;
_Static_assert(sizeof(VdsMount) == 0xA4, "VdsMount is 0xA4 bytes");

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
  }
  if (count > 0 && ksceKernelCopyToUser(user, out, count * sizeof(VdsMount)) < 0) return ERR_COPY;
  return (int)count;
}

// Syscall: copies every mount into `user`, an array of `capacity` entries,
// and returns how many there are, or a negative error.
int vdsusbListMounts(VdsMount *user, int capacity) {
  uint32_t state;
  int r;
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

int module_start(SceSize args, void *argp) {
  tai_module_info_t tai = {0};
  uintptr_t check = 0;
  (void)args;
  (void)argp;

  tai.size = sizeof(tai);
  if (taiGetModuleInfoForKernel(KERNEL_PID, VSTOR_MODULE, &tai) < 0)
    return SCE_KERNEL_START_FAILED;
  if (module_get_offset(KERNEL_PID, tai.modid, CHECK_SEGMENT, CHECK_OFFSET, &check) < 0 || check == 0)
    return SCE_KERNEL_START_FAILED;
  if (!is_path_check((const uint8_t *)check, CHECK_SIZE))
    return SCE_KERNEL_START_FAILED;

  lock = ksceKernelCreateMutex("vdsusb", 0, 0, NULL);
  if (lock < 0) return SCE_KERNEL_START_FAILED;
  patch = taiInjectDataForKernel(KERNEL_PID, tai.modid, CHECK_SEGMENT, CHECK_OFFSET, cleared, CHECK_SIZE);
  if (patch < 0) {
    ksceKernelDeleteMutex(lock);
    lock = -1;
    return SCE_KERNEL_START_FAILED;
  }
  return SCE_KERNEL_START_SUCCESS;
}

int module_stop(SceSize args, void *argp) {
  (void)args;
  (void)argp;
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
