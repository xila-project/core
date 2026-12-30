cmake_minimum_required(VERSION 3.20)
# Configure with the SDK's toolchain file:
#   cmake -S . -B build -DCMAKE_TOOLCHAIN_FILE=<sdk>/cmake/xila-toolchain.cmake -DCMAKE_BUILD_TYPE=MinSizeRel
project(xila_window C)

add_executable(window_c window.c)

# The toolchain file configures C only. Compile C++ with its compiler and flags, and link
# the object with its link rule. The SDK has no C++ library, so it has no exceptions, no
# run-time type information and no guard for the static variables of a function.
set(CMAKE_CXX_COMPILER "${CMAKE_C_COMPILER}")
set(CMAKE_CXX_FLAGS_INIT "${CMAKE_C_FLAGS_INIT} -fno-exceptions -fno-rtti -fno-threadsafe-statics")
set(CMAKE_CXX_FLAGS_MINSIZEREL_INIT "-Os")
enable_language(CXX)
add_library(window_cpp_object OBJECT window.cpp)
add_executable(window_cpp $<TARGET_OBJECTS:window_cpp_object>)
set_target_properties(window_cpp PROPERTIES LINKER_LANGUAGE C)

# `cmake --build build --target window_zig` builds the Zig program. It needs Zig 0.16 or later.
set(ZIG_TARGET -target x86_64-freestanding-none CACHE STRING "The target options of Zig")
add_custom_command(
  OUTPUT window_zig.o
  COMMAND zig translate-c ${ZIG_TARGET} -I ${XILA_SDK_ROOT}/include/posix -I ${XILA_SDK_ROOT}/include
          ${XILA_SDK_ROOT}/include/xila/graphics.h > xila.zig
  COMMAND zig build-obj ${ZIG_TARGET} -O ReleaseSmall -fPIC -fstrip --dep xila
          -Mroot=${CMAKE_CURRENT_SOURCE_DIR}/window.zig -Mxila=xila.zig -femit-bin=window_zig.o
  DEPENDS window.zig
  VERBATIM)
set_source_files_properties(window_zig.o PROPERTIES EXTERNAL_OBJECT TRUE GENERATED TRUE)
add_executable(window_zig EXCLUDE_FROM_ALL window_zig.o)
set_target_properties(window_zig PROPERTIES LINKER_LANGUAGE C)
