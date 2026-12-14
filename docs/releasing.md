# How to release Canopy

This guide covers signing setup, cutting a tagged release on GitHub, updating the AUR packages, and configuring Obtainium for Android updates.

The Linux archive and AUR recipe still install `canopy-gtk` as `canopy`. Switch them to the GPUI binary when the release includes the CEF runtime and launcher and can start outside a source checkout.

## Configure Android signing secrets

GitHub Actions requires four repository secrets to sign tagged Android APKs. If any secret is missing on a tag push, the `android` job fails so a debug-signed APK is never published.

1. Encode your local release keystore to base64 and upload it to GitHub:

   ```sh
   base64 -w 0 /path/to/canopy-release.jks | gh secret set ANDROID_KEYSTORE_BASE64
   ```

2. Set the remaining three secrets from the values in your local `~/.gradle/gradle.properties`:

   ```sh
   gh secret set ANDROID_KEYSTORE_PASSWORD
   gh secret set ANDROID_KEY_ALIAS
   gh secret set ANDROID_KEY_PASSWORD
   ```

## Cut a release

1. Update the version in these files:
   - Set `package.version` in `Cargo.toml`.
   - Set `versionName` and increment `versionCode` by 1 in `android/app/build.gradle`.
   - Set `pkgver` and reset `pkgrel` to `1` in `packaging/aur/canopy-browser/PKGBUILD` and `packaging/aur/canopy-browser-bin/PKGBUILD`.
2. Run the local checks and verify that `Cargo.lock` matches `Cargo.toml`:

   ```sh
   cargo fmt --check
   cargo test --locked
   cargo clippy --locked --all-targets -- -D warnings
   ```

3. Commit the version bump on `main` and push it.
4. Create an annotated tag that matches `Cargo.toml` and `android/app/build.gradle`, then push the tag:

   ```sh
   git tag -a v0.1.0 -m "Release v0.1.0"
   git push origin v0.1.0
   ```

5. Watch the `Release` workflow in GitHub Actions. When the workflow finishes, open the new release on GitHub and verify that it includes three assets:
   - `canopy-vX.Y.Z-linux-x86_64.tar.gz`
   - `canopy-vX.Y.Z-android.apk`
   - `SHA256SUMS`

To test the workflow before tagging, trigger it manually from the Actions tab or with `gh workflow run release.yml`.

## Update the AUR packages

Run these steps after the GitHub Release is published, because `updpkgsums` downloads the release tarballs to compute their checksums. On the first release (`v0.1.0`), `updpkgsums` replaces the initial `SKIP` checksum entry in both `PKGBUILD` files.

1. For each package directory (`packaging/aur/canopy-browser` and `packaging/aur/canopy-browser-bin`), refresh the checksums, regenerate `.SRCINFO`, and lint the `PKGBUILD`:

   ```sh
   cd packaging/aur/canopy-browser
   updpkgsums
   makepkg --printsrcinfo > .SRCINFO
   namcap PKGBUILD
   ```

   Repeat the same commands in `packaging/aur/canopy-browser-bin`.
2. Commit the updated `PKGBUILD` and `.SRCINFO` files to this repository.
3. Copy `PKGBUILD` and `.SRCINFO` from each directory into its corresponding AUR git clone (`aur@aur.archlinux.org:canopy-browser.git` and `aur@aur.archlinux.org:canopy-browser-bin.git`), commit, and push to the AUR.

## Subscribe to Android updates with Obtainium

Android users can track and install signed APKs from GitHub Releases using Obtainium.

1. Open Obtainium and select **Add App**.
2. Enter `https://github.com/Binoui/canopy` as the app source URL.
3. Select **Add**. Obtainium detects `canopy-vX.Y.Z-android.apk` on each new release and prompts to update when a new tag ships.
