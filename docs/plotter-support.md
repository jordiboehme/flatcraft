# Help us support your plotter

"Give me a lever long enough and a fulcrum on which to place it, and I shall move the world." - Archimedes. For a new plotter, the lever is a few facts about it. This page lists the facts that help most. You don't need all of them. Send what you can.

## Why we ask

FlatCraft talks to a plotter only from written facts with their sources. They live in [docs/protocol/](protocol/). We never copy from other drivers and we never read their code while we write ours. So we need facts about your machine, not code.

## The USB id

Every USB device has a vendor ID and a product ID. They tell FlatCraft which machine is plugged in. Silhouette's vendor ID is `0b4d`, for example.

- **macOS:** run `system_profiler SPUSBHostDataType` in Terminal. On an older macOS that prints nothing, run `system_profiler SPUSBDataType`. Copy the "Vendor ID" and the "Product ID" of your plotter.
- **Linux:** run `lsusb`. Copy the `ID 0b4d:112b` part of your plotter's line.
- **Windows:** open Device Manager, right-click the plotter, choose Properties, then the Details tab and the property "Hardware Ids". Copy the line that looks like `USB\VID_0B4D&PID_112B`. Or run this in PowerShell and copy the line of your plotter: `Get-PnpDevice -PresentOnly | Where-Object InstanceId -like 'USB\VID_*' | Format-Table FriendlyName, InstanceId`

## The protocol name

The manual or the spec sheet often names the language the plotter speaks. For example GPGL, HP-GL, HPGL/2 or DMPL. Send the name, and a link or a photo of the page.

## A "print to file" output of a simple cut

If the vendor software or its printer driver can print to a file, cut a 50 mm square and attach that file. Tell us which software and which version made it.

## A USB capture on Windows

A recording of the vendor software talking to the plotter is the best fact of all. Use Wireshark with USBPcap on a Windows PC. The steps are in [docs/capture.md](capture.md), in the part "Plan B1: a Windows PC".

## A FlatCraft debug report

If FlatCraft already sees your plotter, open the Debug panel and press "Save debug report...". Attach the zip to your issue.

Where to find the Debug panel: In Prepare it is Debug in the Panels group of the ribbon. In Cut it is the bug button at the right end of the Cut bar. The report lists Silhouette USB devices and the printer-class HPGL cutters FlatCraft knows (USB ids `0483:5750` and `7447:5419`).

The report holds the USB ids and names of your plotter, the bytes FlatCraft sent and got back, and a short log of your last jobs. FlatCraft cleans it before it saves it:

- Your home folder shows as `~`.
- Names you gave your own presets, machines and materials become placeholders.
- Serial numbers are left out unless you tick the box for them.

If you tick "Add the design file", the report also holds your design. FlatCraft cleans the text of SVG sources the same way. It can't clean pictures or PDFs inside the design file, so they stay as they are. Inkscape also keeps metadata in an SVG, such as a creator name. FlatCraft doesn't remove that. The names of your documents and jobs stay in the report, so we can tell the jobs apart.

Please look into the zip before you attach it. It is your data.

## Please don't

Please don't paste or link code from other drivers. Facts and captures are welcome.
