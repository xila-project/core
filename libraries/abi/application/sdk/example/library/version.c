#include <xila/application.h>

uint32_t library_version(void) {
    return (XILA_VERSION_MAJOR << 16) | XILA_VERSION_MINOR;
}
