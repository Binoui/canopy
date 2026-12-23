# Canopy website

This folder holds the [Canopy website](https://canopy.binoui.dev), including the landing page (`index.html`) and privacy policy (`privacy.html`). Both pages load all their assets locally.

## Build it

```sh
bash site/build.sh
```

The script copies the pages, `style.css`, `site.js`, the logo, the Inter font, and the [desktop screenshots](../docs/development.md#capture-the-desktop-and-gtk-screenshots) into `site/dist`. It checks local files and links to page sections. A broken link stops the build.

Open `site/dist/index.html` to try the tour. Choose **One tab**, **Map**, or **Side by side** and select a screenshot to see it at full size. The tour works without JavaScript. The theme switcher and copy buttons use `site.js`.

`site/dist` is ignored by git, so the pictures and the font are not stored twice.

To check one built page as a single file, add `--preview`. The script inlines `style.css` and `site.js` and rewrites local paths to absolute paths in `site/dist`:

```sh
bash site/build.sh --preview /tmp/canopy-site-preview.html
bash site/build.sh --preview /tmp/canopy-privacy-preview.html --page privacy.html
```

## Deploy on Cloudflare Pages

1. In Cloudflare, create a Pages project connected to the `Binoui/canopy` GitHub repository.
2. Set **Build command** to `bash site/build.sh`.
3. Set **Build output directory** to `site/dist`.
4. Leave **Framework preset** set to **None**.
5. Under **Custom domains**, add `canopy.binoui.dev`.

To send `binoui.dev/canopy` to the site, add a Redirect Rule on the `binoui.dev` zone. Match the URI path `/canopy` or paths that start with `/canopy/`, and redirect with status 301 to `https://canopy.binoui.dev/`.
