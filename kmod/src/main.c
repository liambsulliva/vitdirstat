// vdsusb: lets Sony's virtual USB storage driver (SceUsbstorVStorDriver)
// expose a whole storage device instead of only an image file.
//
// The driver keeps a table of path prefixes that sceUsbstorVStorSetImgFilePath
// accepts. Clearing that table lets the app pass an sdstor0 block device,
// such as the memory card's user partition. Nothing else in the driver
// changes, and stopping the module puts the table back.
//
// The table's place is the same on firmware 3.60 to 3.74. The app checks the
// real firmware version before loading this module, and the module itself
// refuses to patch unless the bytes there still look like a prefix table, so
// an unknown driver build is left alone.

#include <psp2kern/kernel/modulemgr.h>
#include <stdint.h>
#include <taihen.h>

// From taiHEN's module utilities (taihenModuleUtils_stub), which resolve a
// module's segment address the same way on every supported firmware.
int module_get_offset(SceUID pid, SceUID modid, int segidx, uint32_t offset, uintptr_t *addr);

#define VSTOR_MODULE "SceUsbstorVStorDriver"
#define PREFIXES_SEGMENT 0
#define PREFIXES_OFFSET 0x1738
#define PREFIXES_SIZE 0x6E

static SceUID patch = -1;
static const char cleared[PREFIXES_SIZE];

// A prefix table is NUL-separated device prefixes such as "ux0:": only
// printable ASCII and NULs, starting with a string that holds a colon.
static int looks_like_prefixes(const char *p, unsigned int n) {
  int colon = 0;
  unsigned int i;
  if (p[0] == '\0') return 0;
  for (i = 0; i < n; i++) {
    char c = p[i];
    if (c == '\0') continue;
    if (c < 0x20 || c > 0x7E) return 0;
    if (c == ':') colon = 1;
  }
  return colon;
}

int module_start(SceSize args, void *argp) {
  tai_module_info_t tai = {0};
  uintptr_t prefixes = 0;
  (void)args;
  (void)argp;

  tai.size = sizeof(tai);
  if (taiGetModuleInfoForKernel(KERNEL_PID, VSTOR_MODULE, &tai) < 0)
    return SCE_KERNEL_START_FAILED;
  if (module_get_offset(KERNEL_PID, tai.modid, PREFIXES_SEGMENT, PREFIXES_OFFSET, &prefixes) < 0 ||
      prefixes == 0)
    return SCE_KERNEL_START_FAILED;
  if (!looks_like_prefixes((const char *)prefixes, PREFIXES_SIZE))
    return SCE_KERNEL_START_FAILED;

  patch = taiInjectDataForKernel(KERNEL_PID, tai.modid, PREFIXES_SEGMENT, PREFIXES_OFFSET,
                                 cleared, PREFIXES_SIZE);
  if (patch < 0) return SCE_KERNEL_START_FAILED;
  return SCE_KERNEL_START_SUCCESS;
}

int module_stop(SceSize args, void *argp) {
  (void)args;
  (void)argp;
  if (patch >= 0) {
    taiInjectReleaseForKernel(patch);
    patch = -1;
  }
  return SCE_KERNEL_STOP_SUCCESS;
}

int _start(SceSize args, void *argp) __attribute__((weak, alias("module_start")));
