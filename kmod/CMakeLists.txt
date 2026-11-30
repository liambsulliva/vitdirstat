cmake_minimum_required(VERSION 3.16)

if(NOT DEFINED CMAKE_TOOLCHAIN_FILE)
  if(DEFINED ENV{VITASDK})
    set(CMAKE_TOOLCHAIN_FILE "$ENV{VITASDK}/share/vita.toolchain.cmake" CACHE PATH "toolchain file")
  else()
    message(FATAL_ERROR "Set VITASDK to the VitaSDK folder.")
  endif()
endif()

project(vdsusb C)
include("${VITASDK}/share/vita.cmake" REQUIRED)

set(CMAKE_C_FLAGS "${CMAKE_C_FLAGS} -Wl,-q -Wall -Wextra -Werror -O2 -nostdlib -fno-builtin")

add_executable(vdsusb src/main.c)
target_link_libraries(vdsusb
  taihenForKernel_stub
  taihenModuleUtils_stub
  SceSysclibForDriver_stub
  SceIofilemgrForDriver_stub
  SceSysmemForDriver_stub
  SceThreadmgrForDriver_stub
  SceProcEventForDriver_stub
  SceKernelSuspendForDriver_stub
)
set_target_properties(vdsusb PROPERTIES LINK_FLAGS "-nostdlib")

vita_create_self(vdsusb.skprx vdsusb CONFIG exports.yml UNSAFE)
# The import stubs for vdsusb's syscalls (libvdsusb_stub.a), which only the
# bridge links. The app never imports them: see bridge/main.c.
vita_create_stubs(stubs vdsusb ${CMAKE_CURRENT_SOURCE_DIR}/exports.yml KERNEL)

# vdsbridge.suprx: a user module the app loads after vdsusb, so its imports
# of the syscalls resolve, and which hands their addresses to the app.
add_executable(vdsbridge bridge/main.c)
add_dependencies(vdsbridge stubs)
target_link_libraries(vdsbridge ${CMAKE_CURRENT_BINARY_DIR}/libvdsusb_stub.a)
set_target_properties(vdsbridge PROPERTIES LINK_FLAGS "-nostdlib")
vita_create_self(vdsbridge.suprx vdsbridge CONFIG bridge/exports.yml UNSAFE)
