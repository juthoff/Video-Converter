# library

The files the user imported. What belongs here is state and behaviour that every view shares;
how the list looks belongs to `../views/Library.tsx`.

- `LibraryProvider.tsx`: holds the list and reads the files. `useLibrary()` gives a view the
  entries and `add`, `remove` and `clear`. The provider sits above the views in `App.tsx`,
  which is why the list is still there after a switch between them.
- `Inspector.tsx`: shows everything the media model holds about the selected file. A field
  added to the model gets a row here; `Inspector.test.tsx` fails until it has one.
- `labels.ts`: plain-language words for technical values (`ac3` is "Dolby Digital"). The value
  itself is always shown too, so a name that is not in these tables loses nothing.
- `rowWindow.ts`: which rows of a long list have to be in the document.
- `DropZone.tsx`: takes files dropped anywhere on the window into the library and shows the
  overlay while they are dragged over it.

Files are read at most `PROBE_CONCURRENCY` (four) at a time, in list order. A file that cannot
be read becomes a "failed" entry with the reason; it is not reported to the error banner.
