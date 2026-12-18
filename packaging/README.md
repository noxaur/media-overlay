# Publishing Media Overlay

## Homebrew

The [Homebrew tap](https://github.com/noxaur/homebrew-tap) manages its own cask.
Its update workflow checks the latest stable GitHub release every six hours and
can also be run manually. It uses the release tag and GitHub’s SHA-256 digest for the ZIP when
committing an update. No tap credentials are needed in this repository.

## AUR

1. Check availability or ownership of `media-overlay-bin` and register a dedicated
   SSH key with the publishing AUR account. Follow the
   [AUR submission guidelines](https://wiki.archlinux.org/title/AUR_submission_guidelines).
2. Store the private key as the Actions secret `AUR_SSH_KEY`. Set the Actions
   variable `AUR_KNOWN_HOSTS` to the verified OpenSSH known_hosts line for
   `aur.archlinux.org`. Check the fingerprint against the AUR's published host keys.
3. Set the Actions variable `PUBLISH_AUR` to `true`. The job builds the package
   from the release archive, generates `.SRCINFO` and pushes only the recipe,
   launcher and metadata to the AUR.

After the first successful push, verify the AUR install command and update the
availability note in the project README. To retry a failed channel, rerun its
failed job while the release artifacts are available.

## Local check on Arch

Put the Linux release archive in `build/` and use its version without the leading v.

```sh
version=0.1.99
scripts/package-aur.sh "$version"
cp build/MediaOverlay-linux-x86_64.tar.gz "build/aur/media-overlay-$version.tar.gz"
cd build/aur
makepkg --printsrcinfo
makepkg --cleanbuild --force
```
