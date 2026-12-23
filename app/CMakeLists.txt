cmake_minimum_required(VERSION 3.24)
project(cld-help VERSION 0.2.3 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

find_package(Qt6 6.8 REQUIRED COMPONENTS Core Gui Qml Quick QuickControls2 QuickShapes Widgets Network)
qt_standard_project_setup(REQUIRES 6.8)

# KDE frameworks are optional: the app falls back to QSystemTrayIcon and plain requestActivate().
find_package(KF6StatusNotifierItem QUIET)
find_package(KF6WindowSystem QUIET)

qt_add_executable(cld-help
    src/main.cpp
    src/backend.h src/backend.cpp
    src/fmt.h src/fmt.cpp
    src/tray.h src/tray.cpp
    src/appearance.h src/appearance.cpp
)

# Linux: the desktop portal says whether the system is in dark mode (src/portal_linux.cpp).
if(CMAKE_SYSTEM_NAME STREQUAL "Linux")
    find_package(Qt6 6.8 REQUIRED COMPONENTS DBus)
    target_sources(cld-help PRIVATE src/portal_linux.cpp)
    target_link_libraries(cld-help PRIVATE Qt6::DBus)
endif()

set_source_files_properties(qml/Theme.qml qml/FreshState.qml PROPERTIES QT_QML_SINGLETON_TYPE TRUE)

qt_add_qml_module(cld-help
    URI Cadence
    VERSION 1.0
    QML_FILES
        qml/Main.qml
        qml/Theme.qml
        qml/FreshState.qml
        qml/components/charts.js
        qml/components/sim.js
        qml/components/InfoDot.qml
        qml/components/Answer.qml
        qml/components/FreshDot.qml
        qml/components/Card.qml
        qml/components/Chip.qml
        qml/components/Icon.qml
        qml/components/Gauge.qml
        qml/components/Tile.qml
        qml/components/SectionTitle.qml
        qml/components/Banner.qml
        qml/components/NavRail.qml
        qml/components/BottomBar.qml
        qml/components/Skeleton.qml
        qml/components/EmptyState.qml
        qml/components/BarList.qml
        qml/components/WeekChart.qml
        qml/components/HourlyChart.qml
        qml/components/Sparkline.qml
        qml/components/TrendChart.qml
        qml/components/ForecastLogChart.qml
        qml/components/Heatmap.qml
        qml/components/StackBar.qml
        qml/components/Legend.qml
        qml/components/Segmented.qml
        qml/components/Toggle.qml
        qml/components/Stepper.qml
        qml/components/Field.qml
        qml/components/Button.qml
        qml/components/Tip.qml
        qml/components/ApiQuery.qml
        qml/components/Page.qml
        qml/components/SettingRow.qml
        qml/components/FamilyDot.qml
        qml/components/Slider.qml
        qml/components/DayPlanCard.qml
        qml/components/ModesCard.qml
        qml/components/SimulatorCard.qml
        qml/pages/OverviewPage.qml
        qml/pages/WeekPage.qml
        qml/pages/HistoryPage.qml
        qml/pages/StatsPage.qml
        qml/pages/PlanPage.qml
        qml/pages/SettingsPage.qml
    RESOURCES
        icons/cld-help.svg
)

# French is the source language; the English translation (i18n/cadence_en.ts) is compiled to a .qm
# and embedded as a resource (:/i18n/cadence_en.qm, loaded in main.cpp).
find_package(Qt6 6.8 REQUIRED COMPONENTS LinguistTools)
qt_add_translations(cld-help
    TS_FILES i18n/cadence_en.ts
    RESOURCE_PREFIX /i18n
)

target_include_directories(cld-help PRIVATE ${CMAKE_CURRENT_SOURCE_DIR}/src)
target_compile_definitions(cld-help PRIVATE CLD_HELP_VERSION="${PROJECT_VERSION}")
target_compile_options(cld-help PRIVATE -Wall -Wextra -Wpedantic)
target_link_libraries(cld-help PRIVATE
    Qt6::Core Qt6::Gui Qt6::Qml Qt6::Quick Qt6::QuickControls2 Qt6::Widgets Qt6::Network)

if(KF6StatusNotifierItem_FOUND)
    target_link_libraries(cld-help PRIVATE KF6::StatusNotifierItem)
    target_compile_definitions(cld-help PRIVATE HAVE_KSNI=1)
endif()
if(KF6WindowSystem_FOUND)
    target_link_libraries(cld-help PRIVATE KF6::WindowSystem)
    target_compile_definitions(cld-help PRIVATE HAVE_KWINDOWSYSTEM=1)
endif()

if(APPLE)
    # macOS: an app bundle, cld-help.app/Contents/MacOS/cld-help, shown as "Cadence"; it runs
    # against the Qt it was built with (packaging/install.sh copies it to ~/Applications).
    set_target_properties(cld-help PROPERTIES
        MACOSX_BUNDLE TRUE
        MACOSX_BUNDLE_BUNDLE_NAME "Cadence"
        MACOSX_BUNDLE_GUI_IDENTIFIER "io.github.lightzirconite.cld-help"
        MACOSX_BUNDLE_BUNDLE_VERSION "${PROJECT_VERSION}"
        MACOSX_BUNDLE_SHORT_VERSION_STRING "${PROJECT_VERSION}"
        MACOSX_BUNDLE_COPYRIGHT "MIT License")
endif()

install(TARGETS cld-help RUNTIME DESTINATION bin BUNDLE DESTINATION .)
if(NOT APPLE)
    install(FILES icons/cld-help.svg DESTINATION share/icons/hicolor/scalable/apps)
endif()
