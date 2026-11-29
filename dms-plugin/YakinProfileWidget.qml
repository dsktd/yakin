import QtQuick
import Quickshell
import Quickshell.Io
import qs.Common
import qs.Widgets
import qs.Modules.Plugins

PluginComponent {
    id: root

    // Empty while the daemon is down.
    property string profile: ""

    // `yakin-cli watch profile` prints `profile <name>` on subscribe and on every change,
    // and exits when the daemon is not running or goes away; the timer then tries again.
    Process {
        id: watcher
        command: ["yakin-cli", "watch", "profile"]
        running: true
        stdout: SplitParser {
            onRead: line => {
                if (line.startsWith("profile "))
                    root.profile = line.substring(8);
            }
        }
        onExited: {
            root.profile = "";
            retry.start();
        }
    }

    Timer {
        id: retry
        interval: 2000
        onTriggered: watcher.running = true
    }

    pillClickAction: () => Quickshell.execDetached(["yakin-cli", "menu", "toggle"])

    horizontalBarPill: Component {
        Row {
            spacing: Theme.spacingXS
            opacity: root.profile === "" ? 0.5 : 1

            DankIcon {
                name: "sports_esports"
                size: root.iconSize
                color: Theme.surfaceText
                anchors.verticalCenter: parent.verticalCenter
            }

            StyledText {
                text: root.profile === "" ? "yakin off" : root.profile
                font.pixelSize: Theme.fontSizeMedium
                color: Theme.surfaceText
                anchors.verticalCenter: parent.verticalCenter
            }
        }
    }

    verticalBarPill: Component {
        DankIcon {
            name: "sports_esports"
            size: root.iconSize
            color: Theme.surfaceText
            opacity: root.profile === "" ? 0.5 : 1
        }
    }
}
