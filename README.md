<p align="center">
  <img src="assets/icon.png" width="96" alt="Media Overlay app icon">
</p>

<h1 align="center">Media Overlay</h1>

<p align="center">Media Overlay is a fun side project I maintain and use to try out new AI models and tech.</p>

<p align="center">
  <img src="docs/player-states.png" width="760" alt="The vinyl player floating freely, mounted against the right edge, and hidden with only the record and tonearm visible">
</p>

## Features

- See what’s playing on your desktop as a spinning record or CD.
- Switch between black vinyl and a picture disc with the album cover.
- Drag the tonearm to cue a song, or park it to pause.
- Turn the volume knob and skip tracks. The left or upper button goes back, and the right or lower button skips ahead.
- Click the heart to add or remove the current song from [Spotify Liked Songs](#spotify-liked-songs) on macOS and Linux.
- Resize the player or tuck it into the edge of your screen.

## Spotify Liked Songs

Play a song in Spotify desktop and click the heart on the vinyl cabinet. The first click opens Spotify setup in your browser. No Accessibility permission or simulated keystrokes are needed.

1. Create a Web API app in the [Spotify dashboard](https://developer.spotify.com/dashboard). Spotify requires Premium for development mode.
2. Register the exact redirect URI `http://127.0.0.1:43821/callback`. Paste the public Client ID into the setup page. Keep the client secret private.
3. Sign in with the account playing the song. Allow access to the current track and permission to read and change your library. If the song changed during setup, click again on the new song.

The red outline means the song hasn’t been checked. The heart turns gray while the request runs, then solid red for a save or a dark outline for a removal. An orange warning means the change wasn’t confirmed. The heart shows the last result from this overlay. It doesn’t poll Spotify for changes made elsewhere.

Media Overlay stores the client ID and refresh token in `~/.config/media-overlay/spotify.json` with owner-only permissions. Remove that file to reset setup and [revoke access in Spotify](https://www.spotify.com/account/apps/) to disconnect. Builds can supply a registered `MO_SPOTIFY_CLIENT_ID` at compile time or launch to skip client ID entry.
