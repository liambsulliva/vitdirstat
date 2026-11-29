/* Host stand-ins for the VitaSDK declarations promote.c uses. */
#pragma once
#include <stddef.h>
#include <stdint.h>
typedef int SceUID;
typedef int SceMode;
typedef int64_t SceOff;
typedef unsigned int SceSize;
#define SCE_O_RDONLY 0x0001
#define SCE_O_WRONLY 0x0002
#define SCE_O_RDWR 0x0003
#define SCE_O_CREAT 0x0200
#define SCE_O_TRUNC 0x0400
#define SCE_O_EXCL 0x0800
SceUID sceIoOpen(const char *path, int flags, SceMode mode);
int sceIoClose(SceUID fd);
int sceIoRead(SceUID fd, void *data, SceSize size);
int sceIoWrite(SceUID fd, const void *data, SceSize size);
int sceIoRemove(const char *path);
int sceIoRename(const char *from, const char *to);
