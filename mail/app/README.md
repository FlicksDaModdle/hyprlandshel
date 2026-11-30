# Hyprshell Mail, the window, in GPUI

A rewrite of the Qt window in `../qml`, talking to the same background service
(`../core`, hyprshell-maild) over its socket. Run it from here:

    cd mail/app && cargo build --release
    ../../target-gpui/release/hyprshell-mail

(`HYPRSHELL_MAIL_SOCKET=/path` points it at another service, which is how it is
tested against a made-up mailbox.)

Works: the rail of mailboxes and each account's folders, the conversation list,
the reader (conversations as cards, attachments opened with a click), search,
archive / bin / junk / star / unread, and writing: new messages, replies and
forwards, From, To / Cc / Bcc with suggestions from the people you write to,
attachments, signatures, drafts saved as you type and picked up again from
Drafts, send with a few seconds to undo, and the Outbox.

| Key | |
|---|---|
| `c` | write · `r` reply · `a` reply all · `f` forward |
| `j` `k` | next / previous conversation |
| `e` | archive · `#` / Delete bin · `s` star · `u` unread |
| `/` | search · Esc clears it |
| Ctrl+Enter | send · Tab / Shift+Tab between boxes |
| Ctrl+R | check for mail |

Also here: adding and editing accounts (Google and Microsoft sign-in, Gmail app
password, any IMAP account with its servers looked up), Settings (accounts,
reading and writing, templates, address book, sign-in client IDs), snooze, send
later, templates in the editor, and calendar invitations.

Formatted mail is drawn by `hyprshell-mail-html` (../html): Blitz, which is
Firefox's CSS engine (Stylo) with Taffy layout, painted off the UI thread into
pictures this window shows. The helper also reports where every line of text
sits, so the text on the picture can be selected (drag, double-click a word,
triple-click a paragraph, Ctrl+A for all), copied with Ctrl+C, and links
followed with a click (pointer cursor over them). Nothing in a message runs,
and pictures that live on the web stay unloaded for now (inline ones are shown).

Not yet: the Mac-style window buttons, loading web pictures for senders you
allow, and `--compose` / `mailto:`
arguments, so the Qt window is still the installed one.
