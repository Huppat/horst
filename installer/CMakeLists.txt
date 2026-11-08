cmake_minimum_required(VERSION 3.16)
project(horst-installer LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)
set(CMAKE_AUTORCC ON)

find_package(Qt6 REQUIRED COMPONENTS Widgets Network)

# Ergibt den Installer OHNE Paket-Anhang. Das fertige Programm entsteht erst in
# build-installer-arch.sh, indem Paket und Footer angehängt werden.
add_executable(horst-installer-stub
    horst-installer.cpp
    resources.qrc
)

target_link_libraries(horst-installer-stub PRIVATE Qt6::Widgets Qt6::Network)
