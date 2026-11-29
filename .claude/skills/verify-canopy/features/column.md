# The column

The column shows pages in their tree order. A slim rail expands on hover. You can hide it or dock it open from Settings.

## Sub-features

- Rail has a 44 px page inset and widens to 264 px on hover without resizing the page.
- Hidden puts a toggle at the left of the strip. The toggle, a page press, or Escape close its pop-out.
- Open docks the column beside the page. The rest mode survives a restart.
- Folded branches and earlier path pages can be expanded for the window session.
- Fullscreen uses the entire window. The bottom Undo toast and held filmstrip work with the column.

## How to get to it (user POV)

- Open **Settings → Column** and choose **Hidden**, **Rail**, or **Open**.
- Hover over the rail, use the Hidden mode toggle, or choose either strip **+N**.
- Open a page by clicking its row. Click a folded branch's **+N** to unfold it.

## Driving it with canopy-verify

Preconditions:

- Launch with the stress seed and run `$V doctor`.
- Use the default 1240 × 800 window and start in Rail.

1. Open `$V url 'Column proof'` as a child from Ctrl+K. Move the pointer over the page and take a screenshot, then hover at `22 160` and take another. The live viewport readout stays at 1196 × 706. Move out at `500 235`, click `46 235` and check that the readout records a click. The fixture log records page x = 2.
2. Expand the rail and click a named row. Compare the selected page with `$V db "SELECT v.title FROM session s JOIN visits v ON v.id=s.current_id"`.
3. Switch to the keyboard research tree with Ctrl+4 and shorten the window. Hover the rail and scroll inside it if the old branch is out of view. Capture a folded branch and click its **+N**. Navigate or switch trees and return to check that it stays open.
4. Choose Hidden and open its strip toggle. Click the proof page beyond the pop-out and check that the column closes and the click count increases. Open it again and press Escape.
5. Choose Open and return to the proof page. The left edge of the page is x = 264 and the readout is 976 × 706. Scroll the page, quit and start on the same data folder, then compare the scroll readout and the stored position.
6. Click **Fullscreen** on the proof page, capture the window, then press Escape. Hold Ctrl after Ctrl+Tab to capture the filmstrip. Its preview uses the page's aspect ratio.
7. Settle a tree with Ctrl+W. Click the bottom toast's **Undo** and read the restored tree from `tree_state`.

## Gotchas

- Recheck positions after resizing or changing the Column setting. Window width and page width can differ.
- The proof page records viewport, click, scroll and fullscreen events in `fixture.log`. Cleanup copies the log to the evidence folder.
- This recipe exercises X11 input and software rendering. Video, scroll and input under the full-window chrome need a separate trial on NVIDIA Wayland.
