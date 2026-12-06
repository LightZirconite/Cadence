import QtQuick
import Cadence

Rectangle {
    property string family: "other"
    width: 9; height: 9; radius: 3
    color: Theme.family(family)
}
