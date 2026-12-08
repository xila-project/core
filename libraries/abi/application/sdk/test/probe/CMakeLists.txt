cmake_minimum_required(VERSION 3.20)
# Test program for the SDK's POSIX layer; not shipped in the SDK. Configure with the SDK's
# toolchain file: cmake -S . -B build -DCMAKE_TOOLCHAIN_FILE=<sdk>/cmake/xila-toolchain.cmake
project(xila_probe C)

add_executable(probe probe.c)
# Only the main probe needs raw startup and heap access for interoperation and allocation tests,
# and the statistics wrappers that inject native metadata values.
target_link_options(probe PRIVATE --wrap=xila_main --wrap=xila_heap_allocate --wrap=xila_heap_free
                                  --wrap=xila_heap_reallocate --wrap=xila_env_entry
                                  --wrap=xila_directory_get_statistics
                                  --wrap=xila_file_get_statistics)

# Calls the environment accessors without referencing the optional environ table.
add_executable(no-environ no-environ.c)

# Checks GDB symbol registration while the SDK program runs or waits for input.
add_executable(jit-probe jit-probe.c)

# Sockets and name resolution over the host's loopback interface.
add_executable(network network.c)
# The spawn scenario reaches the startup block for the raw process calls.
target_link_options(network PRIVATE --wrap=xila_main)
