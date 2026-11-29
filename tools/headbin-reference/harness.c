/*
 * Runs VitaCompanion's prepare_package_head on the host, with the sceIo
 * calls mapped to POSIX, to make reference head.bin files for
 * vitdirstat-core's headbin tests. See run.sh.
 */
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <sys/stat.h>
#include <unistd.h>

#include "promote.c"

SceUID sceIoOpen(const char *path, int flags, SceMode mode)
{
    int f = 0;
    if ((flags & 3) == SCE_O_RDONLY) f = O_RDONLY;
    else if ((flags & 3) == SCE_O_WRONLY) f = O_WRONLY;
    else f = O_RDWR;
    if (flags & SCE_O_CREAT) f |= O_CREAT;
    if (flags & SCE_O_TRUNC) f |= O_TRUNC;
    if (flags & SCE_O_EXCL) f |= O_EXCL;
    int fd = open(path, f, mode ? mode : 0644);
    return fd < 0 ? -errno : fd;
}
int sceIoClose(SceUID fd) { return close(fd) < 0 ? -errno : 0; }
int sceIoRead(SceUID fd, void *data, SceSize size) { ssize_t n = read(fd, data, size); return n < 0 ? -errno : (int)n; }
int sceIoWrite(SceUID fd, const void *data, SceSize size) { ssize_t n = write(fd, data, size); return n < 0 ? -errno : (int)n; }
int sceIoRemove(const char *path) { return unlink(path) < 0 ? -errno : 0; }
int sceIoRename(const char *from, const char *to) { return rename(from, to) < 0 ? -errno : 0; }
int sceIoMkdir(const char *path, SceMode mode) { return mkdir(path, (mode_t)mode) < 0 ? -errno : 0; }
int sceIoGetstat(const char *path, SceIoStat *out)
{
    struct stat s;
    if (stat(path, &s) < 0) return -errno;
    out->st_mode = S_ISDIR(s.st_mode) ? SCE_S_IFDIR : SCE_S_IFREG;
    out->st_size = s.st_size;
    return 0;
}
int sceSysmoduleIsLoadedInternal(unsigned int id) { (void)id; return -1; }
int sceSysmoduleLoadModuleInternal(unsigned int id) { (void)id; return -1; }
int taiGetModuleExportFunc(const char *m, uint32_t l, uint32_t f, uintptr_t *o) { (void)m; (void)l; (void)f; (void)o; return -1; }

int main(int argc, char **argv)
{
    if (argc != 2) {
        fprintf(stderr, "usage: harness <app folder with sce_sys/param.sfo>\n");
        return 2;
    }
    int r = prepare_package_head(argv[1]);
    printf("%d\n", r);
    return r < 0 ? 1 : 0;
}
