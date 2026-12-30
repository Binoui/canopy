cmake_minimum_required(VERSION 3.21)
project(canopy_cef LANGUAGES C CXX)
list(APPEND CMAKE_MODULE_PATH "${CEF_ROOT}/cmake")
find_package(CEF REQUIRED)
add_subdirectory("${CEF_LIBCEF_DLL_WRAPPER_PATH}" libcef_dll_wrapper)
target_precompile_headers(libcef_dll_wrapper PRIVATE "${CEF_ROOT}/include/cef_client.h")

list(REMOVE_ITEM CEF_LINKER_FLAGS "-Wl,-rpath,.")
add_executable(cef-page main.cc)
SET_EXECUTABLE_TARGET_PROPERTIES(cef-page)
target_link_libraries(cef-page PRIVATE libcef_dll_wrapper "${CEF_LIB_RELEASE}" ${CEF_STANDARD_LIBS} EGL GLESv2 xkbcommon xkbregistry)
set_target_properties(cef-page PROPERTIES BUILD_WITH_INSTALL_RPATH YES INSTALL_RPATH "$ORIGIN")

set(FIELDS "${CMAKE_CURRENT_SOURCE_DIR}/../../src/login_fields.js")
set(FORMS "${CMAKE_CURRENT_SOURCE_DIR}/form_fields.js")
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${FIELDS}" "${FORMS}")
file(READ "${FIELDS}" LOGIN_FIELDS)
file(READ "${FORMS}" FORM_FIELDS)
configure_file(login_script.h.in login_script.h @ONLY)
target_include_directories(cef-page PRIVATE "${CMAKE_CURRENT_BINARY_DIR}")

set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/capture.js")
file(READ "${CMAKE_CURRENT_SOURCE_DIR}/capture.js" CAPTURE)
file(CONFIGURE OUTPUT capture_script.h CONTENT
     [=[constexpr char captureScript[] = R"js(@CAPTURE@)js";]=] @ONLY)

set(CORE "${CMAKE_CURRENT_SOURCE_DIR}/../../src/capture_core.js")
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${CORE}")
file(READ "${CORE}" CAPTURE_CORE)
file(CONFIGURE OUTPUT page_text_script.h CONTENT
     [=[constexpr char pageTextScript[] = R"js((() => {
@CAPTURE_CORE@
return capture(false);
})())js";]=] @ONLY)

set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/passkeys.js")
file(READ "${CMAKE_CURRENT_SOURCE_DIR}/passkeys.js" PASSKEYS)
file(CONFIGURE OUTPUT passkeys_script.h CONTENT
     [=[constexpr char passkeysScript[] = R"js(@PASSKEYS@)js";]=] @ONLY)
