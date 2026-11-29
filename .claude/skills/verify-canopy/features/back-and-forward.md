# Back and Forward

Previous shows where Back goes. Next shows the opened child you saw last among branches still available. A kept child can be Next and shows its dot there.

1. Open the fixture address from `$V url 'Strip proof'`. Click **Add a history step**. Previous should show the same page's favicon and history title, or Back if the entry has no title. Click Previous. Check that the visit ID in `session.current_id` stays the same.
2. Follow a link, then click Previous to return to its parent. Check the visit ID and the Previous and Next tab names.
3. Open a child and click **Later**. Open a different child and put it away from its page menu. Return to the parent. Next should show the kept child with its dot. Click it and verify that `later_at` clears.
4. Repeat with Alt+Left and Alt+Right. If the mouse has physical Back and Forward buttons, try those too. If the page cancels the mouseup event, the mouse button leaves it open.
5. When there are other read children, click the count next to Next. Check that it equals the number of other available children without dots and opens the column and focuses the current row.
