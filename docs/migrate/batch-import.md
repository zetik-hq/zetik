# Batch import of legacy streams

A batch import takes many legacy streams (ZPL II or TSPL) and gives one template per
label structure. It needs the Pro edition. The import of a single stream works in every
edition.

## Label structure

Two streams share a label structure when they hold the same commands with the same
parameters in the same order and differ only by field data:

- ZPL II: the data of `^FD`.
- TSPL: the quoted content at the end of `TEXT` and `BARCODE`.

Commands that do not change the printed dots (level `ignored` in the
[support matrix](support-matrix.md)) do not count. Any other difference, such as a field
moved by one dot, gives two structures and two templates. A ZPL stream and a TSPL stream
never share a structure.

## Variables

Inside a group, the fields are numbered from 1 in source order.

- A field whose data differs between at least two streams of the group becomes the
  string variable `field_<n>` of the template.
- A field whose data never changed stays static. The group report lists these fields.
  Review them: a field that changes on labels outside the batch must be declared by hand.
- A field the stream already makes variable (`^FN`, `^SN`, `^SF`) keeps its own variable.

Variable kinds are not inferred. A variable found by comparing streams is always a string
without a pattern or a length limit, even when every sample looks like a date, a counter
or a number. The report field `variable_kinds_inferred` is always `false`.

A group with one stream has no variable found by comparison.

## Reports

Each group has a report with:

- `fields`: every data field with its rank, command, sample and role (`variable`,
  `static`, or `unbound` when the data changes but its element could not be imported as a
  native layer);
- `streams`: one import report per stream, with its equivalence verdict. The verdict
  compares the reference rendering of the stream with the template rendered with the
  data of that stream. `matches_template` is `false` when a stream imports to other
  layers than the template; its verdict then covers its own import only;
- `notes`: review remarks in plain language.

A stream that cannot be imported (unknown language, strict mode with an unknown command)
is listed in the failures and does not stop the batch.

## Command line

```
zetik-edge import-batch <DIR> [--dpi <203|300|600>] [--out <DIR>] [--strict]
```

The `.zpl`, `.tspl` and `.prn` files directly inside `<DIR>` are read in file name order.
Sub-folders are not visited. A folder holds at most 1000 stream files of at most 4 MiB
each. The output directory (default `<DIR>/zetik-import`) receives:

| File | Content |
| --- | --- |
| `structure-<n>.ir.json` | Template of the n-th label structure |
| `structure-<n>.report.json` | Group report, with the source file of each stream |
| `structure-<n>.ir.assets/legacy/<layer id>.pbm` | One binary PBM per image of the template |
| `batch.report.json` | Source files, groups and failed streams |

Below the Pro edition the command fails and names the edition it needs.

## HTTP API

Both routes need an API key with the Admin scope and take a JSON body. A stream is given
as `text`, or as `base64url` (RFC 4648 Section 5) when it holds binary data. `name` is
optional and only echoed in the response. `language` (`zpl` or `tspl`) is optional; the
content decides when it is absent. `dpi` (203, 300 or 600, default 203) and `strict`
(default `false`) are optional.

### `POST /api/v1/migrate/import` (every edition)

```json
{ "stream": { "name": "carton.zpl", "text": "^XA...^XZ" }, "dpi": 203 }
```

The response holds `name`, `language`, `document` (the IR document), `report` (the import
report with its verdict) and `assets` (each image as a PBM file in Base64url with its
asset reference). A stream is at most 1 MiB.

### `POST /api/v1/migrate/import/batch` (Pro edition)

```json
{ "streams": [ { "name": "a.zpl", "text": "^XA...^XZ" }, { "base64url": "XlhB..." } ] }
```

The response holds `streams` (index, name and language of each stream), `groups` (for each
label structure: `structure`, `document`, `assets` and the group `report`) and `failures`.
A batch holds 1 to 256 streams of at most 1 MiB each and 16 MiB together.

Below the Pro edition the route answers `403` and names the required edition.
