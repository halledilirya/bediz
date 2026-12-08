# Changelog

All notable changes to Bediz are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- A pin shows a button by one of its corners, just right of the top-right one where there is room: faint while the pointer is over the pin, clear when the pointer is on the button or after you click the pin. A click on the button unfolds Copy, Save, Close and More options in a line from it, downwards beside the pin where there is room. They stay out as you use them and fold away with a second click on the button, Esc (a second Esc closes the pin) or a click outside the pin; a right-click on the button opens the pin's menu. Once a copy or save is done, its icon turns into a checkmark for a moment; until then, and while the checkmark shows, saving again does nothing, so quick clicks save one file.
- With window highlighting on, a window selected with a click is copied, saved and pinned with its rounded corners on a transparent background, without the wallpaper or windows that showed behind them, whenever Bediz can capture that window on its own. **Transparent background** turns that off, in the settings and in the right-click menu while a clicked window is selected.
- A window copied or saved on a transparent background can get a soft shadow around it, in a margin that makes the image larger: **Shadow around a clicked window** in the settings, off by default, or **Window shadow** in the right-click menu while such a window is selected. Pins show the window without it.
- **Scrolling capture**, in the bar beside a selection and in the right-click menu, joins a page longer than the screen into one image while you scroll it by hand. A header or footer that stays in place is kept from repeating when Bediz can tell it from the page. The bar shows the image's size, or asks you to scroll back a little when Bediz loses its place. Copy or Save on the bar ends it, as do the screenshot shortcut and quitting Bediz, which copy or save it as Enter does. A selection across monitors is cut to the monitor that holds most of it, and the option is unavailable once the selection is marked up.
- “Copied” and “Saved” can show as a Windows notification instead of where the selection was.

### Changed

- Copying a pin again while its last copy is still on the clipboard leaves the clipboard as it is, so Windows' clipboard history does not fill with the same image. Once anything else is copied, by any app, copying the pin puts it on the clipboard again.
- Apps that paste only a bitmap, not a PNG, show white where a copied image is transparent, instead of black.
- The right-click menu lists the action Enter does first.
- Quit in the tray menu waits for a copy or save still under way, and if one fails, Bediz stays open to show why, as it does for a GIF.

### Fixed

- A blur or pixelation on a see-through part of an opened image keeps that part see-through when copied or saved, instead of filling it with the checker shown behind it.
- With the graphics card fully busy, a screenshot could show an earlier screenshot's selection over the screen. A screenshot taken after another waits up to a quarter of a second for a new image of the desktop, so under such load its selection may open that much later. If no new image comes by then, the screenshot may show the screen as it was earlier.
- With the graphics card busy, a new selection could show the previous one for an instant as it opened. A selection waits up to a tenth of a second for the graphics card to finish drawing it before it shows, which makes that much less likely; if the card needs longer, it shows anyway.

## [0.4.0] - 2026-11-23

### Added

- **Delayed screenshot** in the tray menu takes the screenshot 3, 5 or 10 seconds later, so a menu or a tooltip that closes when a key is pressed can be open when it is taken. The seconds left show in a corner and stay out of the screenshot; Print Screen takes it at once, and the tray menu can cancel it.
- **Copy text or QR code** copies the text in a selection, read on your computer by Windows' own text recognition: press O, or pick it in the bar beside the selection or the right-click menu. The words it read are highlighted; marks count, so text under a black box is not read. When nothing is found, or Windows has no language installed that reads text, a label says so and the clipboard is left as it was.
- Drag across the highlighted words or click one to choose it, and Ctrl+A chooses them all; Ctrl+C, or Copy in the bar, copies the words chosen, or all of them. The selection stays open, so other words can be copied, or the screenshot itself copied or saved.
- **Join lines** copies the text as one line, and **Keep indentation** starts each line with as many spaces as it is indented on the screen, as code needs. Both are in the right-click menu and in the settings, under **Copying text**.
- The language text is read in can be chosen under **Copying text** too; **Automatic** keeps the first of your Windows languages that can read text.
- QR codes are read too, small ones and light on dark included: what a code says is copied instead of the text around it and shown in a label, so a link can be checked before it is pasted; nothing is opened.
- **Pin to screen** keeps a selection, with its marks, on top of every window where it was and just as large as it was shown: press F3, Ctrl+T or a middle-click, or pick it in the bar or the right-click menu. A pin can be dragged, zoomed with the mouse wheel and faded with Ctrl+wheel; the wheel stops on the way where the pin fills its monitor. A pin never takes the keyboard by itself, and its right-click menu copies, saves, zooms and closes it. Moved to a monitor with other scaling, a pin keeps its size in screen pixels.
- The tray menu's **Pins** hides or shows every pin, brings back the last one closed and closes them all. Pins stay out of screenshots, GIFs and screen sharing unless **Show pins in screenshots and screen sharing** is on in the settings.
- The pen and the highlighter show a ring as wide as their stroke around the pointer, and while the wheel or + and − change the width, its size in pixels shows beside the pointer, so it can be set before anything is drawn.

### Changed

- The tray menu is shorter: checking for updates, the log folder and About are under **Help**, and starting with Windows is set in the settings. A new version, once found, shows in the menu as **Update to version …**.
- While a GIF records, **Take a screenshot** in the tray menu is greyed out instead of finishing the recording; **Record ▸ Finish** finishes it.
- A click beside the mark just drawn lets go of it, as Esc does, instead of leaving a dot or a tiny shape there; a drag there still begins the next mark, and the numbered step and the text still place the next one with a click.
- Each marking-up tool keeps its own width while a screenshot or an image is marked up.

## [0.3.1] - 2026-11-19

### Changed

- With more than one monitor, marking up redraws only the monitor the marks are on instead of every monitor.
- With many marks, drawing a new one is smoother: the marks drawn before it are kept as they are instead of being drawn again on every frame.
- Marks follow the pointer more closely while you draw: each frame is drawn from the pointer's newest position once the one before it is on the screen.

### Fixed

- Drawing on an opened image is as smooth as on a screenshot, and the live screen behind it, or behind a GIF selection, keeps moving while you draw, drag or resize with the mouse.
- Less graphics memory stays held after marking up or opening an image; part of it used to stay for minutes after the selection closed.

## [0.3.0] - 2026-11-18

### Added

- Marking up a screenshot before it is copied or saved: a pen, a highlighter, lines, arrows, rectangles, ellipses, text with emoji, numbered steps, an opaque black box that hides what is under it, and a blur and a pixelation that only soften it. Each has a key and a button in a bar beside the selection, with eight colours, a width set with the mouse wheel, undo and redo.
- Marks stay editable until the screenshot is copied or saved: select one to move it, drag its corners, change its colour or width, or delete it. Esc deselects it before it closes the screenshot.
- Text is typed as in any text box: the arrows, Home and End move the caret, Shift selects, Ctrl+A selects it all, Ctrl+Backspace and Ctrl+Delete erase a word, Ctrl+C, Ctrl+X and Ctrl+V copy, cut and paste, and a click puts the caret where it lands. Chinese, Japanese and Korean input methods write in the text itself, with their suggestions beneath it.
- Screen readers such as Narrator say the selection's size as it changes and the tool chosen, and read out the result of a copy or save from a Windows notification.
- Marking up an image from the clipboard or a file with the same tools, from **Open an image** in the tray menu; a large image is copied and saved at its own size.

### Changed

- A click beside a selection keeps it; drag there to start a new one.

## [0.2.0] - 2026-11-13

### Added

- GIF recording of a region on one monitor, started from the tray menu, a shortcut you set in the settings or the selection's right-click menu. A locked region leaves the screen usable until the recording starts.
- While it records, a frame marks the area and a bar shows the time with **Pause**, **Finish**, **Restart** and **Discard**; neither appears in the GIF. The recording stops by itself at its time limit, when the memory set aside for it is full, or when the screen changes or is locked, and says why.
- When a recording is done, the GIF is saved with your screenshots and copied as a file, so it stays animated when you paste it into a chat. A small window plays it, shows its size, length and file size, warns above 10 MB and 15 MB, and copies, shows, opens or deletes it.
- Interface recordings keep their common flat colours exact, which cuts the dither noise on backgrounds.
- Recording settings: frames per second (10 to 30), the largest size (640 to 1920 pixels, or the area's own size), the longest recording (15 seconds to 5 minutes), showing the pointer, a 3, 2, 1 countdown, and whether a finished GIF is copied and shown.
- Quitting while a GIF is still being saved asks first, with its progress: close once it is saved, delete it and close, or cancel.

## [0.1.1] - 2026-11-10

### Changed

- The settings window appears as soon as you open it, in the colours of its theme, and fills in once it is ready.

### Fixed

- The settings window no longer flashes white as it opens.
- The setup file and the uninstaller show Bediz's icon, and the files' details name the copyright holder.

## [0.1.0] - 2026-11-09

### Added

- Screenshots: press Print Screen or click the tray icon, select a region on any monitor or across monitors, then copy it, save it as a PNG or both. The selection can be resized and moved with the mouse or the keyboard; a magnifier shows the pixel and its colour.
- Copying puts a PNG and a bitmap on the clipboard, never on the cloud clipboard; keeping screenshots out of the Win+V history is a setting.
- Saving never replaces a file: a name that exists gets a number. Save as asks before replacing a file you picked.
- Screens with HDR on keep the colours you see.
- A right-click menu on the selection with every action and its key.
- Settings: the shortcut, what Enter does, the folder and the file name, starting with Windows, highlighting the window under the pointer, the "Copied" and "Saved" notices, releasing graphics memory while idle, language, look and accent colour, with a search.
- Updates: check from the tray or the settings, or at every start if you turn that on (off by default). An update is installed only when you choose to, and only when its signature and version match.
- Thirteen languages: Arabic (laid out right to left), Chinese (Simplified), English, French, German, Hindi, Italian, Japanese, Korean, Portuguese, Russian, Spanish and Turkish.
- High contrast themes are followed on the selection and in the settings.
