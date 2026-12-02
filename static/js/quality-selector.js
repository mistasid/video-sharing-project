/*
 * Self-hosted, dependency-free HLS quality selector for Video.js.
 * Requires videojs-contrib-quality-levels (self-hosted alongside this file)
 * to already be loaded before this script runs.
 *
 * Usage: attachQualitySelector(player);
 */
(function () {
    function heightLabel(level) {
        if (level.height) return level.height + 'p';
        if (level.bitrate) return Math.round(level.bitrate / 1000) + 'k';
        return 'Level ' + level.id;
    }

    function attachQualitySelector(player) {
        if (!player.qualityLevels) return; // plugin didn't load - fail quietly, player still works

        var qualityLevels = player.qualityLevels();
        var selectedIndex = -1; // -1 = Auto (ABR)

        var MenuButtonBase = videojs.getComponent('MenuButton');
        var MenuItemBase = videojs.getComponent('MenuItem');

        var button; // assigned below; referenced by handleClick after construction

        class QualityMenuItem extends MenuItemBase {
            constructor(playerObj, options) {
                super(playerObj, options);
                this.levelIndex = options.levelIndex;
            }
            handleClick() {
                selectedIndex = this.levelIndex;
                for (var i = 0; i < qualityLevels.length; i++) {
                    qualityLevels[i].enabled = (selectedIndex === -1 || i === selectedIndex);
                }
                button.update();
            }
        }

        class QualitySelectorButton extends MenuButtonBase {
            constructor(playerObj, options) {
                super(playerObj, options);
                this.controlText('Quality');
            }
            buildCSSClass() {
                return 'vjs-quality-selector ' + super.buildCSSClass();
            }
            createItems() {
                var items = [];
                items.push(new QualityMenuItem(this.player(), {
                    label: 'Auto',
                    levelIndex: -1,
                    selectable: true,
                    selected: selectedIndex === -1,
                }));
                for (var i = 0; i < qualityLevels.length; i++) {
                    items.push(new QualityMenuItem(this.player(), {
                        label: heightLabel(qualityLevels[i]),
                        levelIndex: i,
                        selectable: true,
                        selected: selectedIndex === i,
                    }));
                }
                return items;
            }
        }

        if (!videojs.getComponent('QualitySelectorButton')) {
            videojs.registerComponent('QualitySelectorButton', QualitySelectorButton);
        }

        button = player.controlBar.addChild('QualitySelectorButton', {}, player.controlBar.children().length - 1);

        qualityLevels.on('addqualitylevel', function () {
            button.update();
        });
    }

    window.attachQualitySelector = attachQualitySelector;
})();
