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

The edge can open and close a campaign, run shadow sinks, and store captures.
The following parts of Shadow Mode come in a later release. This guide
describes the behavior they are specified to have where you need it to plan a
campaign:

- the watched folder as a second capture source
- the purge of raw captures after the campaign closes
- re-running the comparison on stored captures
- the PDF certificate of optical equivalence

Until the comparison ships, the `verdict` of every capture is `null`.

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

### 4. Check what arrives

```bash
curl "$EDGE/api/v1/shadow/campaigns/$CAMPAIGN_ID/captures" \
  -H "Authorization: $ZETIK_AUTH"
```

Each capture lists its `sha256`, `size_bytes`, `language`, `captured_at`, the
`sink_id` that received it, and `reply_hex`: the exact bytes the sink wrote
back for that stream, or an empty string when it wrote none. This is the record
to show if someone asks what the edge sent on the wire.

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

While a campaign is open its sinks survive an edge restart: the edge starts
them again when it comes back up.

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

If a sender faults on a `READY_STATUS` sink, set its mirror queue to
unidirectional (disable bidirectional support or status polling in the driver
or port settings) and try again. Record what you found with the sender's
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
- **Capture metadata** is in the edge database: campaign, sink, timestamp,
  SHA-256, size, language, the reply bytes, and the verdict.

Anyone who can read the edge data directory can read every captured label.
Restrict that directory to the edge service account, and remember that backups
of the edge data directory contain the captures too.

A stream received twice (a reprint) is stored once on disk. Each reception
still gets its own metadata row.

### How long it is kept

Raw streams stay on the edge for the whole campaign, then for the purge delay
after the campaign closes. The purge delay is 30 days by default and is
configurable. After that the raw streams are deleted.

So the retention period of the raw personal data is: campaign duration + purge
delay. A 3-week campaign with the default delay keeps label content on the edge
for up to 51 days. Keep campaigns short and close them as soon as you have
enough captures.

The purge removes the raw streams only. Metadata, verdicts and the certificate
are kept so the homologation record survives.

The purge is not in this release. An edge running this release keeps raw
streams until an administrator deletes them. If you close a campaign before
the purge ships, plan the deletion of `shadow-captures` yourself and record it.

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
