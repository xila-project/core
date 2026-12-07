/* Check whether a native integer fits a target's metadata field. */
#ifndef XILA_POSIX_REPRESENTABLE_H
#define XILA_POSIX_REPRESENTABLE_H

#include <limits.h>
#include <stddef.h>
#include <stdint.h>

/* `size` is the width of the type in bytes, `is_signed` its signedness. */
static inline int xila_fits_unsigned(uint64_t value, size_t size, int is_signed) {
    size_t bits = size * CHAR_BIT - (is_signed ? 1 : 0);
    return bits >= 64 || (value >> bits) == 0;
}

static inline int xila_fits_signed(int64_t value, size_t size, int is_signed) {
    if (value >= 0)
        return xila_fits_unsigned((uint64_t)value, size, is_signed);
    if (!is_signed)
        return 0;
    size_t bits = size * CHAR_BIT - 1;
    /* -(value + 1) is the magnitude minus one: no overflow at INT64_MIN. */
    return bits >= 64 || ((uint64_t)-(value + 1) >> bits) == 0;
}

/* True for a signed integer type: the comparison is false for an unsigned type. */
#define XILA_IS_SIGNED(type) ((type)-1 < (type)1)
#define XILA_FITS_UNSIGNED(value, type) \
    xila_fits_unsigned((value), sizeof(type), XILA_IS_SIGNED(type))
#define XILA_FITS_SIGNED(value, type) xila_fits_signed((value), sizeof(type), XILA_IS_SIGNED(type))

#endif
