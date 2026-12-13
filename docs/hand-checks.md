# Hand checks

What only a person at a running app can check: the webview of each system and what leaves the
machine. Each check names the issue it comes from, the steps and what must happen. When a check is
done, write the date, the OS version and the result after it. If it fails, open an issue and link it
here. Issue #97 tracks this list.

Start the app with `npm run tauri dev` and open the developer tools in its window (right-click,
**Inspect**). To see whether something leaves the machine, watch a listener: `nc -lk 9999` on a
port for connections (Windows has no `nc`; `ncat -lk 9999` from Nmap does the same), or a packet
capture such as Wireshark for host lookups and SMB (filters `dns.qry.name == "x.example"` and
`tcp.port == 445`). Each check uses a host the app does not own: `x.example` for lookups,
`127.0.0.1:9999` for connections.

## Every system

- **Previews load and seek** (#119). Open a file that plays directly and one that gets a proxy,
  with a `cover.jpg` beside one of them. Seek to the middle and back. Each thumbnail, cover and
  preview shows, and the seek takes no long wait. Media now comes through the app's own `media`
  scheme, not Tauri's asset protocol.
- **Playback table** (#97). Fill in the table under "Verification" in
  [ADR 0009](decisions/0009-preview-playback.md).

## Windows (WebView2)

- **WebRTC** (#118). In the console:
  `const pc = new RTCPeerConnection({iceServers: [{urls: "turn:127.0.0.1:9999?transport=tcp", username: "u", credential: "p"}]}); pc.createDataChannel("x"); await pc.setLocalDescription(await pc.createOffer());`
  Expected: a `TypeError` at once, since `RTCPeerConnection` is undefined. If it gets further,
  the listener still sees nothing.
- **WebRTC through a new frame** (#148). In the console:
  `typeof document.body.appendChild(document.createElement("iframe")).contentWindow.RTCPeerConnection`
  and `typeof frames[frames.length - 1].RTCPeerConnection` are both `"undefined"`.
- **WebRTC through a frame that has not loaded** (#148). The script cannot reach this one; the
  browser arguments have to stop it. In the console:
  `const f = document.createElement("iframe"); f.src = "https://x.example/"; document.body.appendChild(f); typeof frames[frames.length - 1].RTCPeerConnection`.
  If that is not `"undefined"`, run the WebRTC check above in that frame
  (`new (frames[frames.length - 1].RTCPeerConnection)(…)`). The listener sees nothing.
- **`dns-prefetch`** (#118). Add `<link rel=dns-prefetch href=//x.example>` to `document.head`.
  No lookup of `x.example` is made.
- **`preconnect`** (#149). Add `<link rel=preconnect href=http://x.example/>` and
  `<link rel=preconnect href=http://127.0.0.1:9999/>`. No lookup and no connection.
  `--host-resolver-rules` is what should stop the first; that it stops the second is not known.
- **Download** (#118). In the console:
  `Object.assign(document.body.appendChild(document.createElement("a")), {download: "", href: "http://x.example/f"}).click()`.
  No lookup is made, and no file is saved.
- **Network path** (#119). Put the name of a second machine in place of `host`, and in the
  console set `document.body.appendChild(new Image()).src` to
  `http://media.localhost/%5C%5Chost%5Cshare%5Cx` (what `convertFileSrc(path, "media")` makes on
  Windows), then to `file://host/share/x`. Neither makes the app contact `host` over SMB. Watch
  port 445 in the packet capture, or with `netstat -an` while it runs.

## Linux (WebKitGTK)

WebKitGTK gets no browser arguments, so only the script and WebKitGTK's own defaults stand in the
way. A failure here is a new issue.

- **WebRTC, `dns-prefetch`, `preconnect`** (#118, #149). Do the Windows checks of the same names,
  and the two frame checks (#148).

- **A drag from the page chooses nothing** (#120). In the console, make an element draggable that
  puts `file:///` into its drag data:
  `const d = document.body.appendChild(Object.assign(document.createElement("div"), {draggable: true, textContent: "drag me"})); d.ondragstart = (e) => e.dataTransfer.setData("text/uri-list", "file:///");`
  Drag it a little and drop it in the window. Nothing gets added to the library, and
  `await window.__TAURI_INTERNALS__.invoke("open_preview", {path: "/etc/hostname"})` is refused
  with "it was not dropped or picked".
- **A drop from the file manager still works** (#120). Wait a few seconds after the check above:
  for a second after a drag from the page, any drop is ignored. Then drop a video from the file
  manager on the window. It shows up in the library.

## macOS (WebKit)

- **WebRTC through a frame that has not loaded** (#148). Do the Windows check of that name. Here
  WebKit's own `PeerConnectionEnabled` switch is off (`crates/vc-webkit`), so the frame has no
  `RTCPeerConnection` either.
- **`preconnect`** (#149). Do the Windows check of that name. `LinkPreconnect` is off, so the
  listener sees no connection.
- **A drag from the page chooses nothing** (#120). Do the same as on Linux. On macOS, wry 0.58
  (`src/wkwebview/drag_drop.rs`) reads every file `NSURL` on the drag pasteboard and never checks
  where the drag came from. So the code alone doesn't show that this is safe: it depends on whether
  WebKit puts a page's `file:///` on the pasteboard. If something gets added, open an issue: the
  fix is to tell the page's own drags apart (a drag from the app has an `NSDraggingInfo`
  `draggingSource`, one from Finder does not), as `PageDrag` does on Linux.

## iPhone and iPad

- **Device limits** of the Media Player profile: issue #21, which waits for #14.
