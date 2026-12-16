# Shadow Mode homologation guide

A shadow campaign lets a site prove that Zetik prints the same labels as its
legacy system before it switches over. During the campaign the edge receives a
copy of the production print traffic on a shadow sink, stores each legacy
stream as a shadow capture, and never prints anything.

This page is for the site administrator who runs the campaign and for the data
protection officer who has to document it. It covers how to set up a sink, what
the two reply modes do to the sender, what the edge stores, and for how long.

Shadow campaigns need the Enterprise edition. On a lower edition every route
below answers `403` and the message names Enterprise.

## What is in this release

The edge can open and close a campaign, run shadow sinks, watch a folder as a
second capture source, compare each capture and store its verdict, re-run the
comparison on stored captures, issue the optical equivalence certificate of a
closed campaign as a PDF, and purge the raw streams after the campaign closes.


## How a sink fits in the print flow

A shadow sink is a TCP listener on the edge. It sits off the print path:

- The legacy system keeps printing to the real printer, unchanged.
- You add a second, mirror print queue on the legacy side that sends the same
  jobs to the sink's port on the edge.
- The sink only accepts inbound sessions. It never connects to a printer or to
  any other host. A test in the repository checks this.

The sink is not a proxy. If the edge is down, the mirror queue fails and the
real queue does not notice.

## Set up a campaign

All routes need an API key with the Admin scope, sent in the `Authorization`
header. The examples keep it in `$ZETIK_AUTH` and the edge address in `$EDGE`.

### 1. Open the campaign

```bash
curl -X POST "$EDGE/api/v1/shadow/campaigns" \
  -H "Authorization: $ZETIK_AUTH" -H "Content-Type: application/json" \
  -d '{"name": "Line 4 homologation", "site_id": "site-lyon"}'
```

- `name` and `site_id` are required.
- `size_cap_bytes` is optional. The default is 1 GiB (1,073,741,824 bytes). See
  [Size cap](#size-cap).

The response carries the campaign `id` (it starts with `shc_`) and
`"status": "OPEN"`.

### 2. Declare a sink

```bash
curl -X POST "$EDGE/api/v1/shadow/campaigns/$CAMPAIGN_ID/sinks" \
  -H "Authorization: $ZETIK_AUTH" -H "Content-Type: application/json" \
  -d '{"name": "legacy line 4", "tcp_port": 9101, "language": "ZPL",
       "dpi": 203, "reply_mode": "READY_STATUS"}'
```

| Field        | Values                          | Default        |
| ------------ | ------------------------------- | -------------- |
| `name`       | free text, required             |                |
| `tcp_port`   | 1 to 65535, required            |                |
| `language`   | `ZPL` or `TSPL`, required       |                |
| `dpi`        | resolution of the legacy stream | `203`          |
| `reply_mode` | `READY_STATUS` or `NEVER_REPLY` | `READY_STATUS` |

The stream does not declare its own resolution, so set `dpi` to the resolution
of the printer the legacy system targets. A wrong value will skew the later
comparison.

The sink starts listening as soon as the call returns. The call answers `409`
and leaves no sink behind when:

- the campaign is closed
- a sink of another open campaign already uses the port
- the edge cannot bind the port (another process holds it)

Pick a port that is not the real printer's port on the edge host, and open it
in the firewall between the legacy system and the edge. By default a sink
listens on all IPv4 interfaces of the edge.

Declare one sink per mirror queue. A campaign can have several.

### 3. Point the mirror queue at the sink

On the legacy side, create a second queue (a second printer in the Windows
spooler, a second output in BarTender or NiceLabel, a second device in the ERP)
that targets `<edge address>:<tcp_port>` over raw TCP, and send it the same
jobs as the production queue.

Start with one low-volume line. Watch the mirror queue for the first hour: see
[Third-party senders](#third-party-senders-not-measured).

### 3b. Or drop files in a watched folder

A campaign can also capture files. This suits a legacy system that prints to
file, or a set of sample streams you already have.

```bash
curl -X PUT "$EDGE/api/v1/shadow/campaigns/$CAMPAIGN_ID/watched-folder" \
  -H "Authorization: $ZETIK_AUTH" -H "Content-Type: application/json" \
  -d '{"path": "/srv/zetik-drop/line-4"}'
```

- The edge deletes what it captures, so it only watches folders under one
  directory you name when you start it: `zetik-edge serve --shadow-drop-root
  /srv/zetik-drop`. Without that option every watched folder is refused (`400`).
  Keep the drop root outside the edge data directory (the directory of `--db`).
- `path` must be absolute, exist, sit under the drop root, and be readable and
  writable by the edge service account. A folder in or around the data
  directory is refused. Send `{"path": null}` to stop watching.
- The edge resolves symbolic links in `path` and stores the resolved path, which
  the response returns. A symbolic link dropped in the folder is ignored.
- Two open campaigns cannot watch the same folder (`409`).
- The edge scans the folder once a minute. A file becomes a capture when two
  scans in a row see it with the same size and modification time, so allow up
  to two minutes.
- A captured file is **deleted from the folder**. Drop copies, not originals.
- The language is ZPL for `.zpl` files and TSPL for `.tspl` files. For any
  other extension, such as `.prn`, the edge reads the content the way the
  import does: ZPL when `^XA` comes first, TSPL when a TSPL command line such
  as `SIZE` or `CLS` comes first. A file with neither is not a label stream: it
  is not captured, it stays in the folder, and the edge logs it once. Rename it
  to `.zpl` or `.tspl` if it is one.
- A file does not declare its resolution. Files are compared at 203 dpi unless
  you send `dpi` with the path, for example
  `{"path": "/srv/zetik-drop/line-4", "dpi": 300}`. The value applies to every
  file of the campaign's folder and is the one the certificate reports. Send
  the path again with another `dpi`, then run the comparison again, to correct
  it. Use 203, 300 or 600.
- Hidden files, `.tmp` and `.part` files, empty files and subfolders are
  ignored. Each file is one capture, whatever it contains.
- A folder capture has `"sink_id": null` and an empty `reply_hex`.
- Files count toward the [size cap](#size-cap). Once the cap is reached, or the
  campaign is closed, files stay in the folder untouched.

### 4. Check what arrives

```bash
curl "$EDGE/api/v1/shadow/campaigns/$CAMPAIGN_ID/captures" \
  -H "Authorization: $ZETIK_AUTH"
```

Each capture lists its `sha256`, `size_bytes`, `language`, `captured_at`, the
`sink_id` that received it, and `reply_hex`: the exact bytes the sink wrote
back for that stream, or an empty string when it wrote none. This is the record
to show if someone asks what the edge sent on the wire.

Each capture also carries its `verdict`, set when the capture is recorded:

- `EQUIVALENT`: the legacy stream and the Zetik rendering of its import match
  within the tolerances.
- `NOT_EQUIVALENT`: both were rendered in full and at least one layer differs.
- `INCOMPLETE`: part of the stream was not understood, so nothing is claimed.
  An unknown command, or a sink or watched folder declared at a density other
  than 203, 300 or 600 dpi, gives this verdict.

A capture that holds several labels gets one verdict. The stream is cut into
its labels, at each `^XZ` for ZPL and at each `PRINT` for TSPL, and every label
is compared on its own:

- The printer state a label leaves is applied to the labels after it: `^PW`,
  `^LL`, `^LH`, `^CF`, `^BY` and `~DG` downloads for ZPL; `SIZE`, `REFERENCE`,
  `DIRECTION`, and the image buffer up to the next `CLS` for TSPL.
- One label that differs makes the capture `NOT_EQUIVALENT`. Otherwise, one
  label that was not understood makes it `INCOMPLETE`. The capture is
  `EQUIVALENT` only when every label is.
- Commands left after the last `^XZ` or `PRINT` count as one more label, so a
  stream cut in the middle of a label is still compared.
- A capture with more than 4096 labels is `INCOMPLETE`: the labels past that
  count are not compared.
- A TSPL `PRINT` is compared as one label whatever its copy count.

The `~HS` probes in a stream are ignored by the comparison.

To compute the verdicts again on the stored streams, for example after an edge
upgrade that understands more commands:

```bash
curl -X POST "$EDGE/api/v1/shadow/campaigns/$CAMPAIGN_ID/compare" \
  -H "Authorization: $ZETIK_AUTH"
```

The response counts the captures `compared` and how many are `equivalent`,
`not_equivalent` and `incomplete`. Nothing is captured again. The re-run only
works while the campaign is open: on a closed campaign it answers `409` and the
verdicts stay as they were.

Other read routes:

- `GET /api/v1/shadow/campaigns` lists campaigns, most recent first
- `GET /api/v1/shadow/campaigns/{campaign_id}` returns one campaign, including
  `captured_bytes` and `capture_stopped_at`
- `GET /api/v1/shadow/campaigns/{campaign_id}/sinks` lists its sinks

### 5. Close the campaign

```bash
curl -X POST "$EDGE/api/v1/shadow/campaigns/$CAMPAIGN_ID/close" \
  -H "Authorization: $ZETIK_AUTH"
```

Closing stops the campaign's listeners and frees their ports. Bytes a session
had already received are recorded first. A closed campaign accepts no new sink
and no new capture, and it cannot be reopened. Closing it twice changes nothing.

Closing also issues the certificate, from the verdicts stored at that moment.
Run the comparison before you close.

While a campaign is open its sinks survive an edge restart: the edge starts
them again when it comes back up.

### 6. Download the certificate

The certificate is issued when the campaign closes. Download it:

```bash
curl -o certificate.pdf \
  "$EDGE/api/v1/shadow/campaigns/$CAMPAIGN_ID/certificate.pdf" \
  -H "Authorization: $ZETIK_AUTH"
```

- `GET .../certificate` returns the certificate data as JSON, `404` if none was
  issued.
- `POST .../certificate` returns the certificate already issued, with its
  original issue date. If closing could not issue it, this call issues it. The
  campaign must be closed (`409` otherwise).
- `GET .../certificate.pdf` returns the PDF.
- `GET .../certificate/samples/{structure}/{image}` returns one sample image as
  PNG. `structure` is the page number of the label structure, starting at 1;
  `image` is `reference`, `zetik` or `difference`.

**The purge waits for the certificate.** Issuing it renders the sample captures
from the raw streams. If closing could not issue the certificate, the edge logs
a warning and the purge issues it before it deletes any raw stream. While the
certificate cannot be issued, for example because a stream file is missing,
the raw streams of that campaign are kept past the purge delay and the edge
logs a warning at every purge check. `GET .../certificate` answering `404` on a
closed campaign is the sign to look at the edge log.

What the PDF contains:

- A header: campaign, site, sinks, opening, closing and issue dates, engine
  version, support matrix version, dpi, tolerances, and the rule applied to
  text.
- Totals: captures, label structures, equivalent, not equivalent, incomplete.
- One page per label structure, with one sample capture: reference raster,
  Zetik raster, difference overlay, the layer table of that sample, and the
  number of captures the structure covers. When a structure has a capture that
  is not equivalent or incomplete, the first such capture is the sample.
- An annex with the SHA-256 of every capture and its verdict.

The word "certified" is printed only when every capture is equivalent. One
capture that is not equivalent or incomplete removes it, and the first page
then says that equivalence is not established. A capture that was never
compared counts as incomplete, so run the comparison before you close.

What the certificate proves, and what it does not: each verdict compares the
Zetik rendering of a captured stream with the reference raster drawn by the
Zetik legacy interpreter. No physical printer output is measured, and the PDF
says so on its first page. Text is compared by bounding box, not dot by dot.
The PDF is not digitally signed.

## How a stream becomes a capture

The sink cuts the inbound bytes into captures like this:

- Each `~HS` host status query ends a capture. The capture holds everything
  received since the previous one, including the `~HS` itself.
- Bytes left over when the sender closes the session become one more capture.
- A session that sends 16 MiB without any `~HS` gets that block recorded as a
  capture, and the sink keeps reading.

A sender that probes the status after each label, like the Zetik spooler, gives
one capture per label. A sender that never probes gives one capture per session,
which may hold several labels.

## Reply modes

A sink has one of two reply modes. Choose it per sink when you declare it. It
cannot be changed afterward; declare a new sink on another port instead.

### `READY_STATUS` (default)

The sink answers every `~HS` with a fixed "ready" host status and writes
nothing else.

Be clear about what this is: **a deliberate false status**. No printer stands
behind the sink. The mirror queue is told "ready, no error, nothing in the
buffer" every time, whatever happens on the real line. Paper out, head open or
a paused printer on the production side will never show on the mirror queue.
Do not use the mirror queue's status for anything, and tell the operators who
can see it.

The reply exists for one reason: a bidirectional sender waits for the status
before it sends the next label, and treats silence as a dead printer.

### `NEVER_REPLY`

The sink writes no byte at all. Use it when site policy forbids any byte from
the edge toward the legacy system.

The cost: a bidirectional sender gets no answer to its status query, faults the
mirror queue, and stops after the first label. You capture one label per
attempt until someone restarts the queue. This mode works well only with a
sender that does not wait for a status (a unidirectional queue).

### Measured effect on the Zetik spooler

Both modes are covered by integration tests that use the Zetik spooler as the
sender: window of 1, 300 ms probe timeout, a burst of 5 labels.

| Reply mode     | Labels the sender counts as printed | Sender state after the burst                                   | Captures | Bytes written by the sink     |
| -------------- | ----------------------------------- | -------------------------------------------------------------- | -------- | ----------------------------- |
| `READY_STATUS` | 5 of 5                              | online                                                         | 5        | 82 per `~HS`, 410 in total    |
| `NEVER_REPLY`  | 0 of 5                              | faulted: "printer operation timed out after 300 ms"            | 1        | 0                             |

In `NEVER_REPLY` the fault comes from the sender's own probe timeout: it sends
the first label and its `~HS`, waits 300 ms, and gives up. The sink has already
captured that first label and its probe.

In `READY_STATUS` the sink writes exactly one 82-byte status per `~HS`. A
stream that carries no `~HS` gets no reply.

### TSPL sinks

The reply logic is the same for both languages: a sink answers `~HS` and only
`~HS`. A TSPL sink does not answer TSPL status queries. A bidirectional TSPL
sender that waits for a TSPL status will therefore see a `READY_STATUS` sink
as silent. Capture still works; expect the sender to behave as described under
`NEVER_REPLY`, and confirm it on site.

## Third-party senders: not measured

The numbers above cover the Zetik spooler and nothing else. How a Zebra driver,
BarTender, NiceLabel or an ERP print module reacts to a silent sink or to a
fixed ready status has not been measured. These senders are not in the
simulator. Their status queries, timeouts and retry rules differ by product,
version and port monitor settings.

Treat the first campaign on each kind of sender as the measurement. During the
first hour, observe and write down:

- **The mirror queue state.** Does it stay online, go offline, or show an
  error? After how many labels?
- **Whether jobs pile up.** A stalled mirror queue can fill the spooler of the
  legacy host.
- **Whether the production queue is affected.** It should not be. If the legacy
  software ties the two queues together (a printer pool, a job that waits for
  both outputs), stop and remove the mirror queue.
- **Retries.** A sender that resends on timeout produces repeated captures.
  They share one file on disk, but each counts as a capture.
- **Captures per label.** Compare the number of captures with the number of
  labels printed on the line. One capture holding many labels, or one label
  split over several captures, tells you how the sender probes.
- **`reply_hex` in the capture list.** It shows whether the sender sent `~HS`
  at all. Empty on every capture of a `READY_STATUS` sink means the sender
  never asked.
- **Other status commands.** A sender that asks for something other than `~HS`
  gets no answer in either mode.

If a sender faults on a `READY_STATUS` sink, one thing to try is to set its
mirror queue to unidirectional (disable bidirectional support or status polling
in the driver or port settings). This has not been measured against any sender:
treat it as a lead, not as a fix. Record what you found with the sender's
product and version; it belongs in the homologation file.

## What the edge stores

### Captures are personal data, held in clear

A legacy stream is the full content of a label. On most lines that includes
personal data: recipient names and addresses on shipping labels, patient or
operator names, order references. Treat every capture as personal data.

The edge stores it without encryption:

- **Raw streams** are files in the `shadow-captures` directory next to the edge
  database, one file per distinct stream, named by the lowercase hexadecimal
  SHA-256 of its content: `<database directory>/shadow-captures/<sha256>`. The
  bytes are exactly what the sender sent. Encryption of captures at rest is out
  of scope for Shadow Mode.
- **Capture metadata** is in the edge database: campaign, sink (none for a
  file from the watched folder), timestamp, SHA-256, size, language, the reply
  bytes, and the verdict.
- **Certificates** are files in the `shadow-certificates` directory next to
  the edge database, one directory per campaign:
  `<database directory>/shadow-certificates/<campaign id>/`. It holds
  `certificate.json`, `certificate.pdf` and three PNG images per label
  structure (`structure-0001-reference.png`, `-zetik.png`, `-difference.png`).

Anyone who can read the edge data directory can read every captured label.
Restrict that directory to the edge service account, and remember that backups
of the edge data directory contain the captures too.

A stream received twice (a reprint) is stored once on disk. Each reception
still gets its own metadata row.

### How long it is kept

Raw streams stay on the edge for the whole campaign, then for the purge delay
after the campaign closes. The purge delay is 30 days by default and is
configurable. After that the raw streams are deleted, unless the certificate
of the campaign could not be issued (see
[Download the certificate](#6-download-the-certificate)).

So the retention period of the raw personal data is: campaign duration + purge
delay. A 3-week campaign with the default delay keeps label content on the edge
for up to 51 days. Keep campaigns short and close them as soon as you have
enough captures.

The purge removes the raw streams only. Metadata, verdicts and an issued
certificate with its sample images are kept so the homologation record
survives. The purge never deletes anything in `shadow-certificates`; remove a
certificate directory by hand when the record is no longer needed.

The delay is set for the whole edge when it starts:

```bash
zetik-edge --shadow-purge-delay-days 14
```

The edge checks once a minute. A campaign is purged at the first check after
its `closed_at` plus the delay, and the campaign then shows the time in
`raw_purged_at`. The purge only runs while the edge is running: an edge that is
stopped deletes nothing until it starts again. It runs on every edition, so a
license downgrade does not leave raw streams behind.

A stream that another campaign also captured stays on disk until every
campaign that holds it has been purged.

Close a campaign only when you no longer need to re-run the comparison: a
closed campaign cannot be compared again, and after the purge its streams are
gone. Files still sitting in a watched folder are yours: the purge does not
touch them.

### The certificate sample outlives the purge

The certificate has one page per label structure. Each of those pages prints
one sample capture: its reference raster, the Zetik raster and the difference
overlay. That is a readable image of a real production label, with whatever
names or addresses it carried.

The certificate is kept after the purge, and it is made to be handed to the
quality manager and filed. The sample therefore outlives the purge, on the edge
and wherever the PDF is copied. The purge delay does not apply to it.

The data protection officer should know this before the campaign starts and
either accept it or make sure the samples are acceptable, for example by
capturing on a line or during a run whose labels carry no personal data. The
certificate also lists the SHA-256 of every capture in an annex; a hash is not
readable label content, but it does identify a stream to anyone who still has
it.

## Size cap

Each campaign has a size cap on the total bytes of its captures (1 GiB unless
you set `size_cap_bytes` when you open it). Every capture counts at its full
size, reprints included.

When a stream would take the campaign past the cap:

- That stream is discarded, and so is every later one. Capture does not resume
  for this campaign; open a new one if you need more.
- The campaign records the time in `capture_stopped_at`.
- The edge raises one alert: a `shadow_capture_stopped` event on
  `GET /api/v1/events`, and a warning in the edge log. It is raised once, not
  per discarded stream.
- The listener stays up and keeps replying. A `READY_STATUS` sink still answers
  each `~HS`, so reaching the cap does not put the mirror queue offline.

Check `capture_stopped_at` on the campaign before you close it. A campaign
that hit its cap is missing every label sent after that time.

## Tolerances and certificate validity

The certificate header prints the engine version, the support matrix version,
the dpi and the tolerances used by the comparison. A certificate is valid for
those values only.

Changing a tolerance after a certificate has been issued invalidates that
certificate. The same captures compared under a different tolerance are a
different proof. If a tolerance changes, run a new campaign and issue a new
certificate; do not keep presenting the old one.

## Checklist

Before the campaign:

- [ ] The data protection officer has the retention period (campaign + purge
      delay) and knows the certificate samples are kept.
- [ ] The edge data directory is readable by the edge service account only.
- [ ] The sink port is free on the edge and open from the legacy host.
- [ ] The reply mode is chosen, and operators know a `READY_STATUS` mirror
      queue always shows "ready".

First hour:

- [ ] The mirror queue behavior is observed and written down for each sender.
- [ ] The production queue is unaffected.
- [ ] The capture count matches the labels printed.

Before closing:

- [ ] `capture_stopped_at` is empty, or the gap is understood.
- [ ] The mirror queues are removed from the legacy system.
- [ ] The comparison has run on every capture.

After closing:

- [ ] `GET .../certificate` answers `200` and the PDF is downloaded.
