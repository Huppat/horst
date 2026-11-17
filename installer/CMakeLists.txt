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

# Ohne Komprimierung im Ressourcen-Anhang. rcc nutzt sonst das Standardverfahren dieser
# Qt-Fassung, und dessen Kennzeichen (qt_resourceFeatureZstd) ist ein Symbol der neueren
# Qt-Reihe — mit ihm wäre der Installer auf älteren Fassungen nicht ladbar. Der Anhang ist
# ein einziges Icon, die Komprimierung bringt hier nichts.
set_source_files_properties(resources.qrc PROPERTIES AUTORCC_OPTIONS "--no-compress")

target_link_libraries(horst-installer-stub PRIVATE Qt6::Widgets Qt6::Network)

# Die Stufe VOR dem Qt-Fenster ist ein Shell-Skript (horst-installer-vorab.sh) und wird vom
# Bau-Skript vorangestellt — hier wird nichts daraus gebaut.