# Llamp

A small Winamp-style music player for Linux, written in Rust. It loads
original Winamp 2 skins (`.wsz`) and plays MP3, FLAC, OGG, WAV and M4A files
and internet radio.

## Install it on Fedora

    sudo dnf install cargo gcc pkgconf-pkg-config alsa-lib-devel zenity wl-clipboard playerctl
    ./install.sh

This builds the player and adds it to your application menu, for you alone. The
command is `llamp`. To update, run `./install.sh` in the newer folder. To
remove it, run `./install.sh --uninstall`.

To try a change to the code without installing, use `cargo run --release`.

It needs Rust 1.92 or newer (`cargo --version` shows yours). `zenity` shows
the file dialogs if your desktop has no file chooser of its own, which is
common on Sway. `wl-clipboard` pastes station addresses, and `playerctl` passes
on the media keys on Sway.

`llamp` on its own goes on where you left off: same playlist, song, position,
skin and settings. It waits for you to press play. `llamp ~/Music` replaces the
playlist and starts playing right away. The session is kept in
`~/.local/state/llamp`. Delete that folder to start fresh.

On Sway, the minimize button moves the player to the scratchpad. Bring it back
with Super+minus, Sway's default key for `scratchpad show`. The player reminds
you the first time.

Try a skin, for example one from <https://skins.webamp.org>:

    llamp --skin ~/Downloads/some-skin.wsz

## Media keys

The player answers to the standard media controls of Linux (MPRIS). KDE and
GNOME connect the keyboard's media keys to it by themselves. If yours do
nothing on Sway, add these lines to `~/.config/sway/config` and reload Sway
with Super+Shift+C:

    bindsym XF86AudioPlay exec playerctl play-pause
    bindsym XF86AudioNext exec playerctl next
    bindsym XF86AudioPrev exec playerctl previous

## Keys

| Key | Action |
| --- | --- |
| Z X C V B | previous, play, pause, stop, next |
| Left, Right | back or forward 5 seconds |
| Up, Down, mouse wheel | volume (over the list, the wheel scrolls) |
| L, Shift+L | play files, play a folder |
| E, P | show or hide the equalizer, the playlist |
| J, or the letter I on the display | open or close the library |
| G, or the letter V on the display | open or close the visualizer window |
| Enter, Delete | play or remove the selected tracks |
| Ctrl+A | select all tracks |
| S, R | shuffle, repeat |
| Ctrl+1 to Ctrl+5 | rate the song that is playing, Ctrl+0 removes the rating |
| Shift+R | record the radio, or stop recording |
| K, or the top left corner | choose a skin |
| T, or click the clock | elapsed or remaining time |
| D | window size: 1x, 2x, 3x |
| W, or double-click a title bar | roll up to just the title bar |
| F1, or the letter A on the display | show these keys in the player |

The letters O A I D V on the display are buttons to click. Rest the mouse on any
button to see what it does and its key.

In the playlist, double-click a track to play it and drag tracks to reorder
them. Ctrl+click and Shift+click select several. Drag the bottom right corner
to make the list taller.

## Library

The library shows your music folder. "Choose folder" picks another one, and the
player remembers it. Until you choose, folders named on the command line are
shown instead.

- The left side groups songs by artist or by folder. Click an arrow to open a
  branch, or a name to see its songs.
- Type to search. Every word must appear somewhere in the title, artist, album
  or file name. Escape clears the search.
- Double-click a song, or press Enter, to play it and the rest of the list.
  This replaces the playlist. Shift+Enter adds to the playlist instead.
- Ctrl+click and Shift+click choose several songs. Space pauses.
- The right side shows the cover and details of the song you clicked or that
  started playing. Covers come from the file itself, or from a picture next to
  it such as `cover.jpg`. A narrow window hides this side.

Songs without tags are sorted by their file names, if those look like
"Artist - Title".

## Ratings and play counts

Click the stars in the list to rate a song. Click the same star again to remove
the rating. Ctrl+1 to Ctrl+5 rate all chosen songs. On the right side you can
also rate the album. Until you do, it shows the average of its songs in a
fainter color.

A play counts once you have heard half of a song, or 4 minutes of a long one.

All of this is kept in `~/.local/share/llamp/library.json`, never in your music
files. Back this file up if it matters to you. The version from before the last
start is next to it, as `library.backup.json`. When you move or rename a file,
Llamp recognizes the song by its tags the next time it reads the library.

## Smart playlists

The Smart tab has playlists that fill themselves, such as "Most played" and
"Not rated yet". "New playlist" makes your own: choose the rules, the order, and
at most how many songs. A rule can look at the title, artist, album, genre, year,
rating, album rating, plays, last played, added, length, or the folder and file.
The songs that fit appear below while you edit. All of them, also the ones that
come with Llamp, can be edited and deleted.

## Coming from iTunes

1. In iTunes, or in Apple's Music app, choose File > Library > Export Library.
   This saves an XML file.
2. Copy that file and your music to this computer.
3. In the library, open the Artists tab, press "Import iTunes" and choose the
   file.

This brings over play counts, song and album ratings, and the dates when songs
were last played and added. It doesn't bring over playlists. The songs are found
by title, artist, album and length, so their folders may be different. Songs
that aren't here yet get their numbers when they arrive. Importing twice does no
harm. Files with Apple's copy protection (`.m4p`) can't be played.

## Radio

The Radio tab of the library finds stations. Pick a genre on the left or type a
name. Double-click a station to play it. If you know a station's address, copy
it and press "Paste address", or run `llamp ADDRESS`. Stations can sit in the
playlist among your files, and saved playlists keep them.

The search asks <https://www.radio-browser.info>, a free list kept by
volunteers. It sees what you search for, and only when the Radio tab is open.

To record, press "Record" in the Radio tab, or Shift+R. The files go to a folder
"Radio recordings" in your music folder, one per song if the station tells the
titles. If you start in the middle of a song, you still get it from where you
tuned in. Songs without their beginning or end are marked "(incomplete)".
Stations announce titles a little early or late, so the cuts aren't exact.
Recording works with MP3 and AAC stations.

Radio is live, so pausing it stops it, and also a recording. MP3, AAC and OGG Vorbis stations work.
Stations that only offer HLS (`.m3u8`) don't, and stations in HE-AAC ("AAC+")
sound dull, because the decoder leaves out their high notes.

## Visualizers

Click the small visualizer under the clock to switch between bars,
oscilloscope and off.

The visualizer window shows the spectrum, a scrolling spectrogram, the waves
and the levels of both sides. Click it, or press 1 to 5, to see all of them or
just one. F fills the screen. It is an ordinary window, so Sway tiles it.
Super+Shift+space makes it float.

## Not built yet

The AUTO button of the equalizer only shows a message. Skins with see-through
shapes (`region.txt`) are drawn as full rectangles. Dragging files onto the window works
on X11 but not on Wayland, because the window library (winit 0.30) doesn't
support it there.


The windows snap together as panels inside one real window. Sway ignores
programs that try to place their own windows, even through X11, so separate
windows could never stay attached to each other there.
