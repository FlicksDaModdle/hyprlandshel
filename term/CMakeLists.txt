cmake_minimum_required(VERSION 3.21)
project(hyprshell-term VERSION 1.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)

find_package(Qt6 6.2 REQUIRED COMPONENTS Core Gui Qml Quick)

# The terminal emulation is alacritty_terminal — the parser and grid
# Alacritty runs on — in core/, built with cargo into the build tree and
# linked in statically. The C++ side keeps the pty, the drawing and the
# window; src/htcore.h is the line between them.
find_program(CARGO cargo REQUIRED)
set(HTCORE_DIR ${CMAKE_CURRENT_BINARY_DIR}/core)
set(HTCORE_LIB ${HTCORE_DIR}/release/libhyprterm_core.a)
add_custom_command(
    OUTPUT ${HTCORE_LIB}
    COMMAND ${CARGO} build --release --locked
            --manifest-path ${CMAKE_CURRENT_SOURCE_DIR}/core/Cargo.toml
            --target-dir ${HTCORE_DIR}
    DEPENDS ${CMAKE_CURRENT_SOURCE_DIR}/core/src/lib.rs
            ${CMAKE_CURRENT_SOURCE_DIR}/core/Cargo.toml
            ${CMAKE_CURRENT_SOURCE_DIR}/core/Cargo.lock
    COMMENT "Building the terminal core (cargo)"
    USES_TERMINAL
    VERBATIM)
add_custom_target(hyprterm-core DEPENDS ${HTCORE_LIB})

qt_standard_project_setup(REQUIRES 6.2)

# The C++ types live in a module of their own, for the same reason they do
# in the file manager: a QML singleton that imports the module it is part
# of makes every other singleton in that module depend on it, and QML
# calls that a cyclic dependency.
qt_add_library(hyprterm-backend STATIC)

qt_add_qml_module(hyprterm-backend
    URI Hyprterm.Backend
    VERSION 1.0
    RESOURCE_PREFIX "/"
    SOURCES
        src/sys.cpp src/sys.h
        src/watcher.cpp src/watcher.h
)

target_include_directories(hyprterm-backend PUBLIC ${CMAKE_CURRENT_SOURCE_DIR}/src)
target_link_libraries(hyprterm-backend PRIVATE Qt6::Core Qt6::Gui Qt6::Qml Qt6::Quick)

qt_add_executable(hyprshell-term
    src/main.cpp
    src/ptyproc.cpp src/ptyproc.h
    src/term.cpp src/term.h
    src/termview.cpp src/termview.h
    src/boxdraw.cpp src/boxdraw.h
    src/htcore.h
)

set_source_files_properties(qml/Appearance.qml PROPERTIES QT_QML_SINGLETON_TYPE TRUE)
# The physics the shell and the other apps move with (files/qml), so the
# terminal's menus and fades are the same springs.
set(FILES ${CMAKE_CURRENT_SOURCE_DIR}/../files)
foreach(f Spring.qml ColorSpring.qml MacButtons.qml)
    set_source_files_properties(${FILES}/qml/${f} PROPERTIES QT_RESOURCE_ALIAS qml/${f})
endforeach()

qt_add_qml_module(hyprshell-term
    URI Hyprterm
    VERSION 1.0
    RESOURCE_PREFIX "/"
    QML_FILES
        qml/Main.qml
        qml/Appearance.qml
        qml/TermFrame.qml
        qml/TermMenu.qml
        qml/MonoIcon.qml
        qml/StyledText.qml
        ${FILES}/qml/Spring.qml
        ${FILES}/qml/ColorSpring.qml
        ${FILES}/qml/MacButtons.qml
    RESOURCES
        qml/IconPaths.js
)

target_include_directories(hyprshell-term PRIVATE ${CMAKE_CURRENT_SOURCE_DIR}/src)
add_dependencies(hyprshell-term hyprterm-core)
target_link_libraries(hyprshell-term
    PRIVATE Qt6::Core Qt6::Gui Qt6::Qml Qt6::Quick util
            hyprterm-backendplugin
            ${HTCORE_LIB} ${CMAKE_DL_LIBS} pthread m)

include(GNUInstallDirs)
configure_file(hyprshell-term.desktop.in
               ${CMAKE_CURRENT_BINARY_DIR}/hyprshell-term.desktop @ONLY)
install(TARGETS hyprshell-term RUNTIME DESTINATION ${CMAKE_INSTALL_BINDIR})
install(FILES ${CMAKE_CURRENT_BINARY_DIR}/hyprshell-term.desktop
        DESTINATION ${CMAKE_INSTALL_DATAROOTDIR}/applications)
