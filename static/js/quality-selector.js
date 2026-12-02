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

        var Button = videojs.getComponent('MenuButton');
        var MenuItem = videojs.getComponent('MenuItem');

        var QualityMenuItem = videojs.extend(MenuItem, {
            constructor: function (playerObj, options) {
                MenuItem.call(this, playerObj, options);
                this.levelIndex = options.levelIndex;
            },
            handleClick: function () {
                selectedIndex = this.levelIndex;
                for (var i = 0; i < qualityLevels.length; i++) {
                    qualityLevels[i].enabled = (selectedIndex === -1 || i === selectedIndex);
                }
                button.update();
            },
        });

        var QualitySelectorButton = videojs.extend(Button, {
            constructor: function (playerObj, options) {
                Button.call(this, playerObj, options);
                this.controlText('Quality');
            },
            buildCSSClass: function () {
                return 'vjs-quality-selector ' + Button.prototype.buildCSSClass.call(this);
            },
            createItems: function () {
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
            },
        });

        if (!videojs.getComponent('QualitySelectorButton')) {
            videojs.registerComponent('QualitySelectorButton', QualitySelectorButton);
        }

        var button = player.controlBar.addChild('QualitySelectorButton', {}, player.controlBar.children().length - 1);

        qualityLevels.on('addqualitylevel', function () {
            button.update();
        });
    }

    window.attachQualitySelector = attachQualitySelector;
})();
