# Datapoint catalogue

`datapoints.json` lists the 184 datapoints and 14 other endpoints of the SmartGuard 2.0 local HTTP API, as the manufacturer document «SmartGuard Netzwerk und Datenzugangspunkte» (stamp «11-2025») describes them: https://dokumente.meiertobler.ch/files/product-assets/90355/lvxlo.pdf

Every datapoint entry carries its scope, subsystem, instance range, id, German name, type, unit, minimum, maximum, scale, enum labels, access (`R` or `RW`) and the PDF page. A `remarks` field records where the document is ambiguous. One entry differs from the table of the document: 2052 «EVU-Sperre Befehl» is Boolean, because the document's own read and write examples on page 8 use `false` and `true` where its table says Integer 0/1. The program reads this file at build time; it is the only source of the datapoints the user interface reads and writes.
