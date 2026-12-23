# AOS 严格链单二进制推理引擎目标定义
# 本文件由 build-strict-inference.sh 复制到 pinned llama.cpp 的
# tools/aos-strict-inference/CMakeLists.txt，并由 llama-aos.patch 挂入顶层构建。
# 依赖全部来自 llama.cpp 自带 vendor 与静态库，零外部第三方、零动态 C++ 运行库。

cmake_minimum_required(VERSION 3.16)

find_package(Threads REQUIRED)

set(AOS_TARGET aos-strict-inference)

add_executable(${AOS_TARGET}
    aos-strict-inference.cpp
    aos_strict_protocol.hpp
)

target_compile_features(${AOS_TARGET} PRIVATE cxx_std_17)

# 与 pins.env 中的 AOS_ARCH_FLAGS / AOS_CXX_STATIC_FLAGS 逐项一致
if (NOT DEFINED AOS_ARCH_FLAGS OR "${AOS_ARCH_FLAGS}" STREQUAL "")
    set(AOS_ARCH_FLAGS "-march=x86-64-v3")
endif()
target_compile_options(${AOS_TARGET} PRIVATE
    ${AOS_ARCH_FLAGS}
    -Wall
    -Wextra
    -Wno-unused-parameter
    -Wno-deprecated-declarations
)

target_link_libraries(${AOS_TARGET} PRIVATE
    llama
    ggml
    ggml-base
    ggml-cpu
    cpp-httplib
    vendor-hash
    nlohmann
    Threads::Threads
)

# 严格链 /usr/lib 无 libstdc++.so.6 / libgcc_s.so.1：必须静态链入 GCC 15.2.0 运行库。
# 同时禁用 -rdynamic 与导出动态表膨胀，保持单进程、单二进制。
target_link_options(${AOS_TARGET} PRIVATE
    -static-libstdc++
    -static-libgcc
    -Wl,--as-needed
)

set_target_properties(${AOS_TARGET} PROPERTIES
    RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/bin"
    SKIP_BUILD_RPATH TRUE
    BUILD_WITH_INSTALL_RPATH FALSE
    INSTALL_RPATH ""
)
