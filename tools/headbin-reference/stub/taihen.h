#pragma once
#include <stdint.h>
int taiGetModuleExportFunc(const char *module, uint32_t library, uint32_t function, uintptr_t *out);
