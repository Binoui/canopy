# Canopy website

This folder holds the static site for https://canopy.binoui.dev: a landing page (`index.html`) and a privacy policy (`privacy.html`). It has no dependencies and loads nothing from other sites.

## Build it

```sh
bash site/build.sh
```

The script copies the pages, `style.css`, `site.js`, the logo, the Inter font and the window pictures from `docs/assets/shots` into `site/dist`. It then checks that every local `href`, `src`, `srcset` and `url()` in both pages points to a file in `site/dist`, and that every `#anchor` link points to an `id` on its page. If any link is broken, it prints the link and exits with code 1.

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
