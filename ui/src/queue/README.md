# queue

The export queue as the window follows it. How it looks belongs to `../views/Queue.tsx`.

- `store.ts`: the jobs and their progress as the backend tells them (`onExports`), for React's
  `useSyncExternalStore`. Progress is handed on at most once per frame.
- `QueueProvider.tsx`: keeps one store for the window, above the views in `App.tsx`, and listens
  before it asks for the list, so no change is lost. `useJobs()` gives the list,
  `useJobProgress(id)` one job's progress, and `useUnfinished()` the number for the sidebar's
  badge.

Each row of the Queue view reads only its own job's progress, so a step of one job redraws that
row and not the list. Nothing here changes a job: the commands in `../backend.ts` do, and the
backend answers with the new list.
