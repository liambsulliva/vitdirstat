#pragma once
#include <psp2/io/fcntl.h>
typedef struct SceIoStat { SceMode st_mode; unsigned int st_attr; SceOff st_size; } SceIoStat;
#define SCE_S_IFDIR 0x1000
#define SCE_S_IFREG 0x2000
#define SCE_S_ISREG(m) (((m) & 0xF000) == SCE_S_IFREG)
#define SCE_S_ISDIR(m) (((m) & 0xF000) == SCE_S_IFDIR)
int sceIoGetstat(const char *path, SceIoStat *stat);
int sceIoMkdir(const char *path, SceMode mode);
