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

#include <psp2kern/kernel/modulemgr.h>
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

  patch = taiInjectDataForKernel(KERNEL_PID, tai.modid, CHECK_SEGMENT, CHECK_OFFSET, cleared, CHECK_SIZE);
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
