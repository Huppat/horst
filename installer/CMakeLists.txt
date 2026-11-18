cmake_minimum_required(VERSION 3.16)
project(horst-installer LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)
set(CMAKE_AUTORCC ON)

find_package(Qt6 REQUIRED COMPONENTS Widgets Network)

# Ergibt den Installer OHNE Paket-Anhang. Das fertige Programm entsteht erst in den
# Bau-Skripten, indem Vorab-Stufe (nur Ubuntu), Paket und Footer angehängt werden.
#
# HORST_ARCH_INSTALLER=ON baut die eingefrorene Arch-/CachyOS-Fassung (pacman-Paket), sonst
# die Ubuntu-/Debian-Fassung. build-installer-arch.sh setzt die Option; build-installer.sh
# baut das Fenster gegen die Qt-6.4-Ausrüstung und umläuft dabei CMake.
option(HORST_ARCH_INSTALLER "Installer für Arch/CachyOS (pacman-Paket) bauen" OFF)
if(HORST_ARCH_INSTALLER)
    set(HORST_INSTALLER_QUELLE horst-installer-arch.cpp)
else()
    set(HORST_INSTALLER_QUELLE horst-installer.cpp)
endif()

add_executable(horst-installer-stub
    ${HORST_INSTALLER_QUELLE}
    resources.qrc
)

# Ohne Komprimierung im Ressourcen-Anhang. rcc nutzt sonst das Standardverfahren dieser
# Qt-Fassung, und dessen Kennzeichen (qt_resourceFeatureZstd) ist ein Symbol der neueren
# Qt-Reihe — mit ihm wäre der Installer auf älteren Fassungen nicht ladbar. Der Anhang ist
# ein einziges Icon, die Komprimierung bringt hier nichts.
set_source_files_properties(resources.qrc PROPERTIES AUTORCC_OPTIONS "--no-compress")

target_link_libraries(horst-installer-stub PRIVATE Qt6::Widgets Qt6::Network)

# Die Stufe VOR dem Qt-Fenster ist ein Shell-Skript (horst-installer-vorab.sh) und wird vom
# Ubuntu-Bau-Skript vorangestellt. Der Arch-Bau kennt diese Stufe nicht — hier wird nichts
# daraus gebaut.