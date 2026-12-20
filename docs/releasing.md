# How to release Canopy

Android nightlies publish automatically. To install them, follow the [Obtainium instructions](android.md#automatic-updates). Use a version tag to publish a stable release.

The Linux archive and AUR recipe still install `canopy-gtk` as `canopy`. Switch them to the GPUI binary when the release includes the CEF runtime and launcher and can start outside a source checkout.

## Set up Android signing once

1. In GitHub, create the `android-signing` environment. Allow deployments only from the `main` branch. Do not allow tags.
2. Verify that your release keystore matches the [public certificate](android.md#existing-installations). Keep a private backup outside the repository. Never upload a debug key.
3. Store the keystore and its credentials in the environment. The last three commands prompt for their values.

   ```sh
   base64 -w 0 /path/to/canopy.p12 | gh secret set --env android-signing ANDROID_KEYSTORE_BASE64
   gh secret set --env android-signing ANDROID_KEYSTORE_PASSWORD
   gh secret set --env android-signing ANDROID_KEY_ALIAS
   gh secret set --env android-signing ANDROID_KEY_PASSWORD
   ```

## Check an Android nightly

After a push to `main`, CI builds one unsigned APK. Once the tests and site build pass, a separate job signs it without checking out the source. The publish job checks the package ID, version, certificate and commit. It skips a build if `main` has moved on.

1. Check out the tested commit with full Git history. Keep `main` history intact. The number of commits reachable from the build sets its Android version code.
2. Find the prerelease with `gh release view "android-nightly-$(git rev-list --count HEAD)"`. Expect one APK for arm64 and x86_64. Its version name appends the build number to the base version, for example `0.1.0.1140`.
3. If publication failed, rerun CI for the current tip. A retry can finish an interrupted draft. It leaves published APKs alone.

To check the unsigned build locally, run `./android/gradlew --no-daemon -p android :app:assembleRelease "-PcanopyBuild=$(git rev-list --count HEAD)"`. The output is `android/app/build/outputs/apk/release/app-release-unsigned.apk`.

## Cut a release

1. Update the version in these files:
   - Set `package.version` in `Cargo.toml`.
   - Set the base `versionName` in `android/app/build.gradle`. CI supplies the version code.
   - Set `pkgver` and reset `pkgrel` to `1` in `packaging/aur/canopy-browser/PKGBUILD` and `packaging/aur/canopy-browser-bin/PKGBUILD`.
2. Run the local checks and verify that `Cargo.lock` matches `Cargo.toml`:

   ```sh
   cargo fmt --check
   cargo test --locked
   cargo clippy --locked --all-targets -- -D warnings
   ```

3. Merge the version bump and wait for its Android nightly. Tag the exact commit that produced the nightly. The release workflow verifies and reuses the signed APK from that commit.
4. Create an annotated tag that matches `Cargo.toml` and `android/app/build.gradle`, then push the tag:

   ```sh
   git tag -a v0.1.0 -m "Release v0.1.0"
   git push origin v0.1.0
   ```

5. Watch the `Release` workflow in GitHub Actions. When the workflow finishes, open the new release on GitHub and verify that it includes three assets:
   - `canopy-vX.Y.Z-linux-x86_64.tar.gz`
   - `canopy-vX.Y.Z-android.apk`
   - `SHA256SUMS`

For a dry run, use `gh workflow run release.yml` after the nightly appears. Manual runs check the release files without publishing them.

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
