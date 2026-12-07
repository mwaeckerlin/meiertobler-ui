# Datapoint catalogue

The catalogue gives the server and interface the same definitions for reading values, validating changes and addressing the SmartGuard 2.0. The application embeds [datapoints.json](datapoints.json) during compilation.

## Contents

The file contains 184 datapoints and 14 other endpoints of the local application programming interface, or API. They use HTTP, the Hypertext Transfer Protocol. The source is the manufacturer's [SmartGuard Netzwerk und Datenzugangspunkte](https://dokumente.meiertobler.ch/files/product-assets/90355/lvxlo.pdf), dated 11-2025.

Each datapoint records its scope, subsystem, instance range, identifier, German name, type, unit, minimum, maximum, scale, option labels, access and source page. Access `R` means read-only; `RW` permits reading and writing. The `remarks` field records ambiguities and observed differences from the document.

## Device formats

Datapoint 2052, "EVU-Sperre Befehl", uses the Boolean type. EVU means "Energieversorgungsunternehmen", an energy supply company. The manufacturer's read and write examples on page 8 use `false` and `true`, although the table on page 18 specifies Integer 0/1.

Datapoint 2053 keeps the documented Integer type. Its `remarks` describe the device's observed Boolean response. The reading interpreter accepts that response and displays its option label.
