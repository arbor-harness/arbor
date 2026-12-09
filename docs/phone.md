[← Back to the README](../README.md)

# From your phone

Arbor can be used from a phone's browser while the phone is on the same Wi-Fi as the computer.
Nothing is installed on the phone and nothing goes over the internet: the app on the computer
serves its own interface to the network it is on, and the phone opens it.

*Phone* at the foot of the sidebar switches it on (it is off until you do) and shows a code.
Point the phone's camera at the code and open the link. The page is the same Arbor, laid out one
column wide: the sidebar is behind the menu button, the board's columns are swiped between,
holding a card picks it up to move it, and dialogs fill the screen. Add the page to the home
screen to keep it like an app. The computer has to stay on with Arbor open; a phone that was
asleep connects again by itself.

- **More than one computer.** Each computer with *Phone* switched on tells the network its name.
  The phone's menu lists them under *Computers*, and tapping one goes to it. Scan each
  computer's code once; the phone keeps them apart from then on. A computer whose code this
  phone has not scanned says so when you go to it.
- **Who gets in.** The link in the code carries a token, and whoever has it can run agents on
  the computer, so show the code to nobody. Arbor answers only devices with an address on the
  same private network, and only its own page opened at the computer's address: a website open
  on the phone cannot reach it, with or without the token. *Make a new code* cuts off every
  phone until it scans the new one. The token is kept in `phone.json` beside the board, readable
  only by you.
- **What it does not protect against.** The connection is not encrypted, so someone already on
  your Wi-Fi who records its traffic can read the token. Keep it to a network you trust, and
  switch it off on one you share with strangers.
- **Dictation** is not offered on the phone: it records at the computer. The phone keyboard's
  own dictation works in every box.
- **If the phone cannot open the link:** check both are on the same Wi-Fi (not a guest
  network, which keeps devices apart), and that the computer's firewall lets port 7717 in. A
  VPN on the computer is fine: Arbor gives the address of the home network, not the VPN's. If
  the computer's address changes, scan the code again.
- A development build (`npm run tauri dev`) serves the phone what its dev server makes.
