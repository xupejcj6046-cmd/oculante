# Only the vendored libjpeg-turbo Release objects need this workaround.
# Rust's cmake integration can replace the Visual Studio release flags.
if(CMAKE_CURRENT_SOURCE_DIR MATCHES "libjpeg-turbo$" AND NOT CMAKE_C_FLAGS_RELEASE MATCHES "/O2")
  set(CMAKE_C_FLAGS_RELEASE "${CMAKE_C_FLAGS_RELEASE} /O2" CACHE STRING "Optimized MSVC release" FORCE)
endif()
