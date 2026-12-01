/*
 * uClibc compatibility for the Goke vendor libraries.
 *
 * The libraries are built against uClibc, while OpenIPC runs musl. musl takes
 * their libc calls, but a few uClibc-specific symbols are missing and mmap()
 * has a different ABI. OpenIPC's majestic carries the same shim and exports it
 * from the executable, this is the equivalent for Rust binaries. The symbols
 * are exported dynamically because the vendor libraries on the link line
 * reference them.
 */
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/syscall.h>
#include <unistd.h>

/* musl declares mmap() with a 64-bit off_t, keep it out of the way */
#define mmap musl_mmap
#include <sys/mman.h>
#undef mmap

/*
 * uClibc's character class table (used by libsecurec's scanf), indexed by
 * any `char` or EOF value, i.e. -128..255, with the glibc bit layout:
 * _ISbit(bit) = bit < 8 ? (1 << bit) << 8 : (1 << bit) >> 8 (little endian).
 * Only the C locale: characters >= 0x80 have no class.
 */
#define ISBIT(bit) ((unsigned short)((bit) < 8 ? ((1 << (bit)) << 8) : ((1 << (bit)) >> 8)))
#define C_UPPER ISBIT(0)
#define C_LOWER ISBIT(1)
#define C_ALPHA ISBIT(2)
#define C_DIGIT ISBIT(3)
#define C_XDIGIT ISBIT(4)
#define C_SPACE ISBIT(5)
#define C_PRINT ISBIT(6)
#define C_GRAPH ISBIT(7)
#define C_BLANK ISBIT(8)
#define C_CNTRL ISBIT(9)
#define C_PUNCT ISBIT(10)
#define C_ALNUM ISBIT(11)

#define AT(c) [(c) + 128]
#define RANGE(a, b) [(a) + 128 ... (b) + 128]
#define C_PUNCT_ALL (C_PUNCT | C_PRINT | C_GRAPH)

static const unsigned short ctype_table[384] = {
	RANGE(0x00, 0x08) = C_CNTRL,
	AT('\t') = C_CNTRL | C_SPACE | C_BLANK,
	RANGE('\n', '\r') = C_CNTRL | C_SPACE,
	RANGE(0x0e, 0x1f) = C_CNTRL,
	AT(' ') = C_SPACE | C_BLANK | C_PRINT,
	RANGE('!', '/') = C_PUNCT_ALL,
	RANGE('0', '9') = C_DIGIT | C_XDIGIT | C_ALNUM | C_PRINT | C_GRAPH,
	RANGE(':', '@') = C_PUNCT_ALL,
	RANGE('A', 'F') = C_UPPER | C_ALPHA | C_XDIGIT | C_ALNUM | C_PRINT | C_GRAPH,
	RANGE('G', 'Z') = C_UPPER | C_ALPHA | C_ALNUM | C_PRINT | C_GRAPH,
	RANGE('[', '`') = C_PUNCT_ALL,
	RANGE('a', 'f') = C_LOWER | C_ALPHA | C_XDIGIT | C_ALNUM | C_PRINT | C_GRAPH,
	RANGE('g', 'z') = C_LOWER | C_ALPHA | C_ALNUM | C_PRINT | C_GRAPH,
	RANGE('{', '~') = C_PUNCT_ALL,
	AT(0x7f) = C_CNTRL,
};

/* A pointer to the entry of character 0, like uClibc's */
const unsigned short *__ctype_b = &ctype_table[128];

/* uClibc's MB_CUR_MAX expands to a call of this */
size_t _stdlib_mb_cur_max(void)
{
	return MB_CUR_MAX;
}

int __fgetc_unlocked(FILE *stream)
{
	return fgetc_unlocked(stream);
}

/*
 * uClibc's off_t is 32 bits, musl's is always 64. On ARM EABI a 64-bit
 * argument is 8-byte aligned on the stack, so musl's mmap() would read the
 * offset from the wrong slot when called from the vendor libraries (which map
 * physical memory through it). This mmap() takes a 32-bit offset, unsigned to
 * cover physical addresses above 2 GiB, and calls mmap2 directly.
 *
 * Being exported from the executable it also replaces mmap() for Rust code.
 * Rust's std only creates anonymous mappings (signal stacks), whose offset is
 * forced to 0 so the 64-bit callers' padding word doesn't matter. Mapping a
 * file at a non-zero offset through libc::mmap from Rust is not supported in
 * a binary linked with goke-sys.
 */
void *mmap(void *addr, size_t len, int prot, int flags, int fd, uint32_t off)
{
	if (flags & MAP_ANONYMOUS)
		off = 0;
	if (off & 4095) {
		errno = EINVAL;
		return MAP_FAILED;
	}
	return (void *)syscall(SYS_mmap2, addr, len, prot, flags, fd, off >> 12);
}
