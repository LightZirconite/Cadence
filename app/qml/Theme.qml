pragma Singleton
import QtQuick
import Cadence

// Design tokens. Dark is the reference; light is its own selected palette (not an inversion).
QtObject {
    id: t

    // --theme (screenshots) first, then the choice made in the settings, then the desktop's mode
    readonly property string mode: Backend.forcedTheme.length > 0 ? Backend.forcedTheme : Backend.themeMode
    readonly property bool dark: mode === "dark" ? true : mode === "light" ? false : Backend.systemDark

    // ---- surfaces: deep, quiet neutrals; cards lift by a step, hairlines do the rest
    readonly property color bg:          dark ? "#0D0E12" : "#F4F5F8"
    readonly property color rail:        dark ? "#0A0B0E" : "#FBFBFD"
    readonly property color surface:     dark ? "#15161C" : "#FFFFFF"
    readonly property color surface2:    dark ? "#1C1E25" : "#F2F3F7"
    readonly property color surface3:    dark ? "#252832" : "#E8EAF0"
    readonly property color border:      dark ? "#22242C" : "#E5E7EC"
    readonly property color borderStrong: dark ? "#323541" : "#D2D6DE"
    readonly property color track:       dark ? "#23262F" : "#EBEDF2"
    // soft drop shadow under cards (light theme only: on dark, the step in surface is enough)
    readonly property color shadow:      dark ? "transparent" : Qt.rgba(0.07, 0.09, 0.16, 0.05)

    // ---- ink
    readonly property color text:        dark ? "#EEF0F4" : "#12141A"
    readonly property color text2:       dark ? "#A4AAB6" : "#4F5663"
    readonly property color text3:       dark ? "#6C7281" : "#8A909C"
    readonly property color inkOnAccent:    "#FFFFFF"

    // ---- accent (user's Plasma accent #315BEF; lifted on dark for contrast of thin marks) and a
    // violet partner for the few gradients (brand mark, primary action, page glow)
    readonly property color accent:      dark ? "#6E8CFF" : "#315BEF"
    readonly property color accentFill:  "#3B63F0"
    readonly property color accent2:     dark ? "#9B7BFF" : "#7A55E8"
    readonly property color accentSoft:  dark ? Qt.rgba(0.43, 0.55, 1.0, 0.14) : Qt.rgba(0.19, 0.36, 0.94, 0.08)

    // ---- semantic tones
    readonly property color ok:          dark ? "#3DC994" : "#11916A"
    readonly property color warn:        dark ? "#F0A63E" : "#B86E00"
    readonly property color danger:      dark ? "#F4646E" : "#D23645"
    readonly property color opportunity: dark ? "#A898FF" : "#6A50D8"
    readonly property color info:        dark ? "#6E93FF" : "#2F62E9"

    function tone(name) {
        switch (name) {
        case "ok": return ok
        case "warn": return warn
        case "danger": return danger
        case "opportunity": return opportunity
        default: return info
        }
    }
    function toneSoft(name, a) {
        const c = tone(name)
        return Qt.rgba(c.r, c.g, c.b, a === undefined ? (dark ? 0.13 : 0.10) : a)
    }
    function alpha(c, a) { return Qt.rgba(c.r, c.g, c.b, a) }
    function mix(a, b, f) {
        return Qt.rgba(a.r + (b.r - a.r) * f, a.g + (b.g - a.g) * f, a.b + (b.b - a.b) * f, 1)
    }

    // ---- one colour per model family, same in every chart (validated categorical order)
    readonly property color fable:    dark ? "#3987E5" : "#2A78D6"
    readonly property color opus:     dark ? "#D95926" : "#EB6834"
    readonly property color sonnet:   dark ? "#199E70" : "#1BAF7A"
    readonly property color haiku:    dark ? "#C98500" : "#EDA100"
    readonly property color other:    dark ? "#D55181" : "#E87BA4"
    readonly property color nonLocal: dark ? "#5D626E" : "#B4B8C1"
    function family(f) {
        switch (f) {
        case "fable": return fable
        case "opus": return opus
        case "sonnet": return sonnet
        case "haiku": return haiku
        case "non_local": return nonLocal
        default: return other
        }
    }
    readonly property var familyOrder: ["fable", "opus", "sonnet", "haiku", "other", "non_local"]

    // ---- type
    readonly property string fontFamily: "Inter"
    readonly property int fsDisplay: 46
    readonly property int fsHero: 30
    readonly property int fsTitle: 26
    readonly property int fsH2: 15
    readonly property int fsBody: 13
    readonly property int fsSmall: 12
    readonly property int fsMicro: 11

    // ---- shape & spacing
    readonly property int radius: 18
    readonly property int radiusSmall: 11
    readonly property int gap: 16
    readonly property int pad: 22

    // ---- motion: short, eased, and nothing in screenshot mode
    readonly property int dur: Backend.animations ? 220 : 0
    readonly property int durFast: Backend.animations ? 120 : 0
}
