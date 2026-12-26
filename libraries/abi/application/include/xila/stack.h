/* The stack size that a native program declares. */
#ifndef XILA_STACK_H
#define XILA_STACK_H

#include <stdint.h>

#ifdef __cplusplus
#define XILA_STACK_SIZE_ASSERT static_assert
#else
#define XILA_STACK_SIZE_ASSERT _Static_assert
#endif

/* Declare the usable bytes of the stack of the main thread. Use it one time for each
   program, outside a function: XILA_STACK_SIZE(6144);
   The board gives at least its minimum. It refuses a program above its maximum. A program
   without this declaration gets the default stack of the board. The loader reads the ELF
   note "XILA" of type 5. */
#define XILA_STACK_SIZE(bytes)                                                               \
    XILA_STACK_SIZE_ASSERT((bytes) > 0 && (bytes) <= UINT32_MAX,                             \
                           "the stack size must be from 1 to UINT32_MAX bytes");             \
    __attribute__((section(".note.xila.abi"), aligned(4), used)) static const struct {       \
        uint32_t name_size, descriptor_size, type;                                           \
        char name[8];                                                                        \
        uint32_t size;                                                                       \
    } xila_stack_size_note = {5, 4, 5, "XILA", (bytes)}

#endif
