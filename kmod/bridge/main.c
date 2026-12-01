// vdsbridge: the user-side half of vdsusb's syscalls.
//
// The app can't import vdsusb's syscalls itself. A process's imports are
// resolved once, when it starts, and vdsusb loads later, so an import made
// then would stay unresolved and the first call would jump to address 0.
// This small user module is loaded after vdsusb, so its own imports
// resolve. They're ordinary imports, not weak ones, and the bridge imports
// nothing newer than the copies it must recognise: it asks a module's ABI
// through vdsusbListMounts (see module_version), so even an older copy
// left loaded never leaves an entry that would jump to address 0. Its module_start writes their addresses into a table the app
// passes in argp, and the app calls only through that table.

#include <psp2/kernel/modulemgr.h>
#include <stdint.h>

int vdsusbListMounts(void *out, int capacity);
int vdsusbBegin(int mount_id);
int vdsusbExposed(int on);
int vdsusbEnded(void);
int vdsusbEnd(void);

#define BRIDGE_VERSION 2
// As in kmod/src/main.c.
#define VDSUSB_VERSION_QUERY (-0x5644)

// The loaded vdsusb's ABI: 2 or later answer it, older copies return a
// negative error (they take the query for a too-small array).
static int module_version(void) {
  return vdsusbListMounts(NULL, VDSUSB_VERSION_QUERY);
}

// Shared with the app (crates/vitdirstat/src/usb/bridge.rs): same fields,
// same order. The app fills `size`; the bridge fills the rest, `version`
// last.
typedef struct {
  uint32_t size;
  uint32_t version;
  int (*list_mounts)(void *out, int capacity);
  int (*begin)(int mount_id);
  int (*exposed)(int on);
  int (*ended)(void);
  int (*end)(void);
  int (*module_version)(void);
} VdsBridge;
_Static_assert(sizeof(VdsBridge) == 0x20, "VdsBridge is 0x20 bytes");

int module_start(SceSize args, void *argp) {
  VdsBridge *b;
  if (args != sizeof(VdsBridge *) || argp == NULL) return SCE_KERNEL_START_FAILED;
  b = *(VdsBridge **)argp;
  if (b == NULL || b->size != sizeof(VdsBridge)) return SCE_KERNEL_START_FAILED;
  b->list_mounts = vdsusbListMounts;
  b->begin = vdsusbBegin;
  b->exposed = vdsusbExposed;
  b->ended = vdsusbEnded;
  b->end = vdsusbEnd;
  b->module_version = module_version;
  __atomic_store_n(&b->version, BRIDGE_VERSION, __ATOMIC_SEQ_CST);
  return SCE_KERNEL_START_SUCCESS;
}

int module_stop(SceSize args, void *argp) {
  (void)args;
  (void)argp;
  return SCE_KERNEL_STOP_SUCCESS;
}

int _start(SceSize args, void *argp) __attribute__((weak, alias("module_start")));
