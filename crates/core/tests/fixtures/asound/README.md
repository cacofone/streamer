# Fixtures of `/proc/asound`

`headphones_stream0.txt` and `cards_real.txt` are **real captures** from the machine of the author, taken
on 2026-12-12. The other files are **reconstructed**: they follow the layout that the Linux kernel
prints (`sound/usb/proc.c`) and the modes that were measured earlier
(`docs/local-usb-output-findings.md`), because that device was not plugged in.

To capture a device, plug it in and run:

```sh
cat /proc/asound/cards
for c in /proc/asound/card*; do echo "== $c"; cat $c/usbid $c/usbbus 2>/dev/null; cat $c/stream0 2>/dev/null; done
```

- `headphones_stream0.txt` (real): headphones with a USB-C input (1234:5678): `S16_LE` at 48, 44.1, 32,
  22.05, 16 and 8 kHz, `S24_3LE` at 96 and 48 kHz, and a mono capture mode.
- `cards_real.txt` (real): the list of cards of that machine, with the headphones as card 1.
- `dock_stream0.txt`: a USB-C dock (17e9:6015): `S16_LE` at 48 kHz only, in 6 and 2 channels.
- `continuous_stream0.txt`: a device that gives its rates as a range (made up, to test that form).
- `cards.txt`: the list of cards, with the two USB devices and two that are not USB.
