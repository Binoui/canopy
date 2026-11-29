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
- Hover over the rail, use the Hidden mode toggle at `22 68`, or choose either strip **+N**.
- Press Ctrl+Shift+E (**Show the tree**) to focus the current row in any rest mode.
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

## Put away and Tidy

1. Shorten the window and choose Open. Open a read branch and a child. Put the branch away with its row's **×** and confirm that the parent becomes current. Capture the toast and read `visits.branch_settled_at`. Click **Undo** and check that the mark clears.
2. Put the branch away again. Expand **N put away** beneath its parent. Check the head's descendant count. Click **reopen** and verify the selected ID and cleared mark. Use the header button when there are groups under more than one parent.
3. Open `$V url 'Column actions'` as a new tree. Middle-click **Column sound**, open the queued row, and click **Play sound**. Return to its parent. The sound icon stays on that branch. Create a sibling with a kept dot and at least two eligible read branches. Include one read child below the current page.
4. Click **Tidy**. Capture the disabled button and the two protected branches. Read all changed heads in one query and compare their marks. Click the toast's **Undo**. Read the marks again and confirm that Tidy is enabled.
5. In each rest mode, press Ctrl+Shift+E, then Down and Enter. Read the selected visit. In Rail and Hidden, the overlay closes and the page receives the next key. In Open, press Menu to verify that the row still has focus. Press Escape twice to close the menu and return focus to the page. Change **Show the tree** in Keyboard shortcuts and repeat in each mode with the new keys.
6. Drag a column row onto another tree tab. Read its stored parent to confirm the move.

## Gotchas

- Recheck positions after resizing or changing the Column setting. Window width and page width can differ.
- The proof page records viewport, click, scroll and fullscreen events in `fixture.log`. Cleanup copies the log to the evidence folder.
- This recipe exercises X11 input and software rendering. Video, scroll and input under the full-window chrome need a separate trial on NVIDIA Wayland.
