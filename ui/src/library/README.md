# library

The files the user imported. What belongs here is state and behaviour that every view shares;
how the list looks belongs to `../views/Library.tsx`.

- `LibraryProvider.tsx`: holds the list and reads the files. `useLibrary()` gives a view the
  entries and `add`, `remove` and `clear`. The provider sits above the views in `App.tsx`,
  which is why the list is still there after a switch between them.
- `DropZone.tsx`: takes files dropped anywhere on the window into the library and shows the
  overlay while they are dragged over it.

Files are read at most `PROBE_CONCURRENCY` (four) at a time, in list order. A file that cannot
be read becomes a "failed" entry with the reason; it is not reported to the error banner.
