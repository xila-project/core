/*
 * From musl 1.2.5, src/stdlib/bsearch.c (MIT licence, see COPYRIGHT).
 * Changed: <stddef.h> instead of <stdlib.h>, which freestanding builds do not
 * have.
 */
#include <stddef.h>

void *bsearch(const void *key, const void *base, size_t nel, size_t width, int (*cmp)(const void *, const void *))
{
	void *try;
	int sign;
	while (nel > 0) {
		try = (char *)base + width*(nel/2);
		sign = cmp(key, try);
		if (sign < 0) {
			nel /= 2;
		} else if (sign > 0) {
			base = (char *)try + width;
			nel -= nel/2+1;
		} else {
			return try;
		}
	}
	return NULL;
}
