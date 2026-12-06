pragma Singleton
import QtQuick
import Cadence

// Design tokens. Dark is the reference; light is its own selected palette (not an inversion).
QtObject {
    id: t

    readonly property bool dark: Backend.forcedTheme === "dark" ? true
                               : Backend.forcedTheme === "light" ? false
                               : Qt.styleHints.colorScheme !== Qt.ColorScheme.Light

    // ---- surfaces
    readonly property color bg:          dark ? "#111216" : "#F3F4F7"
    readonly property color rail:        dark ? "#0D0E11" : "#ECEEF2"
    readonly property color surface:     dark ? "#18191E" : "#FFFFFF"
    readonly property color surface2:    dark ? "#20222A" : "#F1F2F6"
    readonly property color surface3:    dark ? "#292C35" : "#E6E8EE"
    readonly property color border:      dark ? "#25272F" : "#E2E4EA"
    readonly property color borderStrong: dark ? "#343743" : "#CFD3DB"
    readonly property color track:       dark ? "#262933" : "#E7E9EF"

    // ---- ink
    readonly property color text:        dark ? "#ECEDF1" : "#15171C"
    readonly property color text2:       dark ? "#A2A7B3" : "#535965"
    readonly property color text3:       dark ? "#6D727F" : "#878D99"
    readonly property color inkOnAccent:    "#FFFFFF"

    // ---- accent (user's Plasma accent #315BEF; lifted on dark for contrast of thin marks)
    readonly property color accent:      dark ? "#6187FF" : "#315BEF"
    readonly property color accentFill:  "#315BEF"
    readonly property color accentSoft:  dark ? Qt.rgba(0.38, 0.53, 1.0, 0.14) : Qt.rgba(0.19, 0.36, 0.94, 0.09)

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
    readonly property int fsTitle: 22
    readonly property int fsH2: 15
    readonly property int fsBody: 13
    readonly property int fsSmall: 12
    readonly property int fsMicro: 11

    // ---- shape & spacing
    readonly property int radius: 16
    readonly property int radiusSmall: 10
    readonly property int gap: 16
    readonly property int pad: 20

    // ---- motion: short, eased, and nothing in screenshot mode
    readonly property int dur: Backend.animations ? 220 : 0
    readonly property int durFast: Backend.animations ? 120 : 0
}
