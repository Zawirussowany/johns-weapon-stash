/*
 * John's Weapon Stash game plugin (an .asi, loaded by the ASI loader that Lenny's Mod Loader uses).
 *
 * The game's archives are encrypted with keys that exist only while the game runs. When the app asks
 * for them (it writes JohnsWeaponStash\key-prefix.bin: the 32 bytes every archive key starts with),
 * this plugin looks through the game's memory for blocks that start with those bytes and writes them
 * to JohnsWeaponStash\found-keys.bin. The app checks every block against the known fingerprints and
 * keeps only real keys, in the player's stash folder. Nothing is sent anywhere, and the plugin does
 * nothing at all when no request is waiting.
 *
 * By kserezz. Build: x86_64-w64-mingw32-gcc (see build.sh).
 */
#include <windows.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>

#define PREFIX_LEN 32
#define KEY_LEN 288
#define MAX_FOUND 2048
#define CHUNK (4u << 20)

static char g_dir[MAX_PATH + 32];
static unsigned char g_prefix[PREFIX_LEN];
static unsigned char (*g_found)[KEY_LEN];
static int g_count;

static void say(const char *fmt, ...) {
    char path[MAX_PATH + 32];
    snprintf(path, sizeof path, "%s\\plugin.log", g_dir);
    FILE *f = fopen(path, "a");
    if (!f) return;
    SYSTEMTIME t;
    GetLocalTime(&t);
    fprintf(f, "%04d-%02d-%02d %02d:%02d:%02d ", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    va_list ap;
    va_start(ap, fmt);
    vfprintf(f, fmt, ap);
    va_end(ap);
    fputc('\n', f);
    fclose(f);
}

static int read_file(const char *name, void *buf, DWORD len) {
    char path[MAX_PATH + 32];
    snprintf(path, sizeof path, "%s\\%s", g_dir, name);
    HANDLE h = CreateFileA(path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    if (h == INVALID_HANDLE_VALUE) return 0;
    DWORD got = 0;
    BOOL ok = ReadFile(h, buf, len, &got, NULL);
    CloseHandle(h);
    return ok && got == len;
}

static void keep(const unsigned char *block) {
    for (int i = 0; i < g_count; i++)
        if (memcmp(g_found[i], block, KEY_LEN) == 0) return;
    if (g_count < MAX_FOUND) memcpy(g_found[g_count++], block, KEY_LEN);
}

/* Copies memory that may vanish while we look: ReadProcessMemory fails instead of crashing. */
static SIZE_T copy_mem(const void *addr, void *buf, SIZE_T len) {
    SIZE_T got = 0;
    if (!ReadProcessMemory(GetCurrentProcess(), addr, buf, len, &got)) return 0;
    return got;
}

static void scan(unsigned char *buf) {
    MEMORY_BASIC_INFORMATION mbi;
    unsigned char *addr = (unsigned char *)0x10000;
    unsigned long long bytes = 0;
    int before = g_count;
    DWORD t0 = GetTickCount();
    while (VirtualQuery(addr, &mbi, sizeof mbi) == sizeof mbi) {
        unsigned char *base = (unsigned char *)mbi.BaseAddress;
        SIZE_T size = mbi.RegionSize;
        DWORD p = mbi.Protect;
        int readable;
        readable = mbi.State == MEM_COMMIT && !(p & (PAGE_GUARD | PAGE_NOACCESS)) &&
                   (p & (PAGE_READONLY | PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READ |
                         PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY)) &&
                   mbi.Type != MEM_MAPPED;
        /* never look at our own buffers */
        if (readable && !(base <= buf && buf < base + size) &&
            !(base <= (unsigned char *)g_found && (unsigned char *)g_found < base + size)) {
            for (SIZE_T off = 0; off < size; off += CHUNK - KEY_LEN) {
                SIZE_T want = size - off < CHUNK ? size - off : CHUNK;
                SIZE_T got = copy_mem(base + off, buf, want);
                if (got < PREFIX_LEN) {
                    if (want <= CHUNK - KEY_LEN) break;
                    continue;
                }
                bytes += got;
                for (SIZE_T i = 0; i + PREFIX_LEN <= got;) {
                    unsigned char *hit = memchr(buf + i, g_prefix[0], got - PREFIX_LEN + 1 - i);
                    if (!hit) break;
                    SIZE_T at = hit - buf;
                    if (memcmp(hit, g_prefix, PREFIX_LEN) == 0) {
                        unsigned char block[KEY_LEN];
                        if (at + KEY_LEN <= got) {
                            keep(buf + at);
                        } else if (copy_mem(base + off + at, block, KEY_LEN) == KEY_LEN) {
                            keep(block);
                        }
                    }
                    i = at + 1;
                }
                if (want <= CHUNK - KEY_LEN) break;
            }
        }
        addr = base + size;
        if ((ULONG_PTR)addr >= 0x7FFFFFFF0000ull) break;
    }
    say("scan: %llu MB read in %lu ms, %d new block(s), %d in all", bytes >> 20, GetTickCount() - t0,
        g_count - before, g_count);
}

static void write_found(void) {
    char tmp[MAX_PATH + 32], path[MAX_PATH + 32];
    snprintf(tmp, sizeof tmp, "%s\\found-keys.tmp", g_dir);
    snprintf(path, sizeof path, "%s\\found-keys.bin", g_dir);
    HANDLE h = CreateFileA(tmp, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        say("can't write %s (error %lu)", tmp, GetLastError());
        return;
    }
    DWORD n;
    for (int i = 0; i < g_count; i++) {
        unsigned int len = KEY_LEN;
        WriteFile(h, &len, 4, &n, NULL);
        WriteFile(h, g_found[i], KEY_LEN, &n, NULL);
    }
    CloseHandle(h);
    if (!MoveFileExA(tmp, path, MOVEFILE_REPLACE_EXISTING)) say("can't move %s (error %lu)", tmp, GetLastError());
}

static DWORD WINAPI worker(LPVOID unused) {
    (void)unused;
    if (!read_file("key-prefix.bin", g_prefix, PREFIX_LEN)) return 0; /* nothing asked for */
    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    say("plugin loaded; looking for the archive keys");
    unsigned char *buf = VirtualAlloc(NULL, CHUNK, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    g_found = VirtualAlloc(NULL, (SIZE_T)MAX_FOUND * KEY_LEN, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    if (!buf || !g_found) {
        say("out of memory");
        return 0;
    }
    /* the keys turn up while the game starts; look a few times */
    static const DWORD waits[] = {8000, 15000, 30000, 60000, 120000};
    for (unsigned k = 0; k < sizeof waits / sizeof waits[0]; k++) {
        Sleep(waits[k]);
        scan(buf);
        write_found();
    }
    say("done; the app can read the game's files once it has checked these keys");
    VirtualFree(buf, 0, MEM_RELEASE);
    return 0;
}

BOOL WINAPI DllMain(HINSTANCE inst, DWORD reason, LPVOID reserved) {
    (void)reserved;
    if (reason == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(inst);
        char exe[MAX_PATH];
        DWORD n = GetModuleFileNameA(NULL, exe, MAX_PATH);
        char *slash = n ? strrchr(exe, '\\') : NULL;
        if (!slash) return TRUE;
        *slash = 0;
        snprintf(g_dir, sizeof g_dir, "%s\\JohnsWeaponStash", exe);
        HANDLE t = CreateThread(NULL, 0, worker, NULL, 0, NULL);
        if (t) CloseHandle(t);
    }
    return TRUE;
}
