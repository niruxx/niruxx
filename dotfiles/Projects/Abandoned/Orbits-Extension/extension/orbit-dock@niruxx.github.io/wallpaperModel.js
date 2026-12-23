// SPDX-License-Identifier: GPL-3.0-or-later

const ANIMATED_EXTENSIONS = new Set([
    '264', '265', '3g2', '3gp', 'apng', 'asf', 'avi', 'divx', 'f4v', 'flv',
    'gif', 'hevc', 'm2t', 'm2ts', 'm2v', 'm4v', 'mkv', 'mov', 'mp4', 'mpe',
    'mpeg', 'mpg', 'mts', 'mxf', 'nut', 'ogv', 'rm', 'rmvb', 'roq', 'ts',
    'webm', 'webp', 'wmv', 'y4m',
]);

export function isAnimatedWallpaper(path) {
    const extension = path.split('.').pop()?.toLowerCase();
    return ANIMATED_EXTENSIONS.has(extension);
}
