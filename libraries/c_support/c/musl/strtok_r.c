/*
 * From musl 1.2.5, src/string/strtok_r.c (MIT licence, see COPYRIGHT).
 * Changed: <stddef.h> and the declarations of `strspn` and `strcspn` instead
 * of <string.h>, which freestanding builds do not have.
 */
#include <stddef.h>

size_t strspn(const char *, const char *);
size_t strcspn(const char *, const char *);

char *strtok_r(char *restrict s, const char *restrict sep, char **restrict p)
{
	if (!s && !(s = *p)) return NULL;
	s += strspn(s, sep);
	if (!*s) return *p = 0;
	*p = s + strcspn(s, sep);
	if (**p) *(*p)++ = 0;
	else *p = 0;
	return s;
}
