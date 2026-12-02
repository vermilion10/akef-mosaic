<div align="center">

# akef-mosaic

Capture a whole Arknights: Endfield AIC or sub-PAC base as one clean, HUD-free image.

![Windows](https://img.shields.io/badge/platform-Windows%2010%2B-0078D6?logo=windows)
![Rust](https://img.shields.io/badge/built%20with-Rust-B7410E?logo=rust)

</div>

![akef-mosaic capturing a base, with the pinned preview filling in](docs/assets/demo.webp)

Taking a picture of a large base usually means dozens of screenshots, then lining them up by hand in an image editor while working around the quest tracker, toolbars and buttons that cover the map. akef-mosaic does both steps for you. Pan the top view, and it records the game window, aligns every frame automatically and exports a single high-resolution image with no HUD.

## Features

- **Live capture.** Grabs the game window through Windows Graphics Capture while you pan. No input is sent to the game, and the mouse cursor is never recorded.
- **Automatic alignment.** Frames are matched with FFT phase correlation and refined at full resolution, so they line up to the pixel. You can pan in any order and revisit areas.
- **Automatic HUD removal.** While you pan, the app learns which pixels stay fixed on screen (quest, buttons, toolbars, including translucent panels and text that fades while the camera moves) and leaves them out of both matching and the export. Matching uses a central capture region with a preset for the Endfield top view, while the export can fill the base's outer edges from the rest of the screen, so parts the camera cannot center on still make it in.
- **Recovers from interruptions.** If you open a menu or leave the top view, tracking pauses and resumes as soon as you pan back over a part of the base that is already captured. Before relocking, the position is checked against every overlapping frame, so rows of identical machines don't cause misplaced frames.
- **Camera rotation.** Turning the view with the game's rotate key (<kbd>Ctrl</kbd>+<kbd>R</kbd>) is detected automatically, and frames from every orientation are stitched upright into one map. Frames in the starting orientation are preferred, so map labels all face the same way; turned frames fill what the others never saw. Rotating moves the base out from under the HUD, which helps fill edges the camera cannot otherwise reach.
- **Pinned preview.** An optional always-on-top window shows the mosaic and the camera position while the game has focus.
- **Import.** Stitches screenshots you already took, in any order, or a screen recording (needs FFmpeg).
- **Two export modes.** *Seamless* takes each pixel from the frame where it was nearest the center. *Clean* takes the median of overlapping frames, which removes hover tooltips, popups and moving units.
- **Export** to PNG, JPEG or lossless WebP at full resolution, optionally trimmed to a clean rectangle by cutting mostly empty outer rows and columns.

## How it works

```mermaid
flowchart LR
    A[Game window<br/>or imported images] --> B[Crop to the<br/>capture region]
    A --> M[Learn HUD mask<br/>from static pixels]
    M --> C
    B --> C[Coarse match<br/>phase correlation]
    C --> D[Full-resolution<br/>refinement]
    D --> E{Moved far enough<br/>from saved frames?}
    E -- yes --> F[Keep as keyframe]
    E -- no --> G[Update position only]
    F --> H[Live preview]
    F --> I[Export: seamless<br/>or median blend]
```

Because the top view is a straight-down camera, moving it only shifts the picture, so every frame can be placed by a single offset. The HUD stays fixed on screen while the map moves, which is how the HUD mask finds it.

## Installation

Download `akef-mosaic.exe` from the latest release on the Releases page and run it. There is nothing to install.

| Requirement | Notes |
|---|---|
| Windows 10 version 1903 or later | Needed for Windows Graphics Capture. Windows 11 also hides the yellow capture border. |
| FFmpeg (optional) | Only for importing screen recordings. `ffmpeg` and `ffprobe` must be on `PATH`. |

## Usage

### Live capture

1. Open Endfield and enter the top view of the base. Keep the game window visible; Windows stops sending frames while a window is minimized.
2. In akef-mosaic, choose the **Endfield** window (it is selected automatically when the game is running) and press **Start capture**.
3. Optionally tick **Pinned preview window** to keep a small always-on-top view of the mosaic beside the game. It stays on top of windowed and borderless games, but not of exclusive fullscreen.
4. Switch to the game and pan slowly across the base with the keyboard or by dragging. The green box in the preview shows where the camera is. The HUD mask is learned during the first couple of seconds of panning; the status under **Hide HUD automatically** shows when it is active.
5. When everything is covered, press **Stop capture**, pick an export mode and press **Export image**.

> [!TIP]
> If part of the base stays hidden under the HUD at the edges, press <kbd>Ctrl</kbd>+<kbd>R</kbd> to rotate the view and pan along that edge again. Tracking pauses for a moment during the turn and picks up once the rotated view matches what is already captured.

> [!IMPORTANT]
> Do not zoom the camera while capturing. Alignment assumes the scale stays the same for every frame.

### Importing screenshots or a recording

Use **Screenshots…** to select any number of images, or **Screen recording…** for a video. Screenshots must have the same resolution, and neighbouring shots need some overlap; about a third of the screen is enough. Images that cannot be matched are skipped and reported in the status bar.

### Adjusting the capture region

The region is the part of each frame that is used. The default preset fits the Endfield top view at 16:9 and keeps the HUD out even before the mask has been learned, which gives the most reliable start. Press **Edit region…** to change it:

- Drag the edges, corners or the whole box over the frame preview. The learned HUD mask is shown in red.
- **Fit to HUD** sets the region to the largest area free of the learned HUD.
- **Relearn HUD** forgets the mask, for example after resizing the window or changing the UI scale.
- **Endfield preset** restores the default.

With **Fill edges from the whole screen** enabled (the default, requires the HUD mask), pixels outside the region are used wherever no frame covers the map from inside its region. The game stops the camera at the edge of the base, so without this the outermost strip of a small base would stay hidden under the side of the screen.
- Press **Apply**. Changing the region clears the current mosaic, so set it before you start.

> [!TIP]
> If tracking is lost right at the start, the region probably contains HUD that has not been masked yet. Press **Endfield preset**, or keep panning for a moment so the mask can be learned.

### Fixing mistakes

| Action | How |
|---|---|
| Remove the last kept frame | **Undo last** or <kbd>Ctrl</kbd>+<kbd>Z</kbd> |
| Remove a bad frame | Right-click it in the preview, then **Remove frame here** |
| Pan / zoom the preview | Drag / mouse wheel; double-click to fit |

### Options

| Option | Default | Effect |
|---|---|---|
| Frame spacing | 0.25 | How far, as a fraction of the region, the view must move before a new frame is kept. Lower values keep more frames, which gives the Clean export more samples to work with. |
| Match threshold | 0.70 | Minimum similarity for a frame to be accepted. Raise it if frames land in the wrong place; lower it if tracking is lost too easily. |

Settings are saved to `%APPDATA%\akef-mosaic\settings.txt`.

<details>
<summary>Tips for the best result</summary>

- Collapse the bottom build toolbar so more of the screen is usable.
- Keep about half a screen of overlap between moves. Slow, steady panning works best.
- Move the mouse off the map, or use the Clean export, to get rid of the hover tooltip.
- The preview is shown at reduced resolution; the exported image is full resolution.

</details>

## Building from source

Requires a recent stable Rust toolchain (edition 2024).

```powershell
git clone https://github.com/vermilion10/akef-mosaic
cd akef-mosaic
cargo build --release
```

The executable is written to `target\release\akef-mosaic.exe`.

Tests run the stitcher on frames cut from a large image with a fake HUD painted over them, and check that every frame lands at its true position:

```powershell
$env:AIC_TEST_WORLD = "path\to\large-image.png"
cargo test --release
```
