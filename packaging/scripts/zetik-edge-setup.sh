#!/usr/bin/env bash
# Register one network printer in Zetik Edge, with its pool and a 100 x 150 mm parcel label template.
# Everything goes through the public REST API. Run it again at any time: it only adds what is missing.
set -euo pipefail

EDGE_URL="${ZETIK_EDGE_URL:-http://127.0.0.1:4175}"
EDGE_URL="${EDGE_URL%/}"
POOL_ID="pool-parcel-labels"
POOL_NAME="Parcel labels"
PRINTER_ID="printer-parcel-labels"
PRINTER_NAME="Parcel label printer"
TEMPLATE_ID="tpl-parcel-shipping"
TEMPLATE_SLUG="parcel-shipping"
TEMPLATE_NAME="Parcel label 100 x 150 mm"

KEY_RULE="Never give the key as an argument: set ZETIK_ADMIN_KEY, or type the key when the script asks for it."

# Child processes must not inherit the key, whatever the caller exported.
unset ADMIN_KEY
ADMIN_KEY="${ZETIK_ADMIN_KEY-}"
unset ZETIK_ADMIN_KEY

die() {
  printf 'ERROR: %s\n' "$1" >&2
  shift
  [ "$#" -eq 0 ] || printf '       %s\n' "$@" >&2
  exit 1
}

usage() {
  printf '%s\n' \
    "Usage: zetik-edge-setup [--dpi 203|300|600] [PRINTER_ADDRESS[:PORT]]" \
    "" \
    "Registers a ZPL network printer in Zetik Edge, with its pool and a parcel label template." \
    "The script asks for the address when you leave it out. The port is 9100 unless you give one." \
    "" \
    "  --dpi   Resolution of the printer. The default is 203." \
    "  --help  Show this text." \
    "" \
    "Environment:" \
    "  ZETIK_ADMIN_KEY  API key with the admin scope. The script asks for it when it is not set." \
    "  ZETIK_EDGE_URL   Address of Zetik Edge. The default is http://127.0.0.1:4175."
}

check_tools() {
  local tool missing=""
  for tool in curl jq timeout; do
    command -v "${tool}" >/dev/null 2>&1 || missing="${missing:+${missing}, }${tool}"
  done
  [ -z "${missing}" ] || die "This script needs tools that are missing on this machine: ${missing}." \
    "Install them, then run the script again."
}

# Next to this script in an archive, under /usr/share in a package.
find_template() {
  local here candidate
  here="$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")"
  for candidate in "${here}/parcel-shipping.zetik.json" "${here}/../share/zetik-edge/parcel-shipping.zetik.json"; do
    if [ -r "${candidate}" ]; then
      printf '%s\n' "${candidate}"
      return
    fi
  done
  die "parcel-shipping.zetik.json is missing. Keep it in the same folder as this script."
}

# The refused text is not shown, because it can hold a password.
check_edge_url() {
  [[ "${EDGE_URL}" =~ ^https?://([A-Za-z0-9.-]+|\[[0-9A-Fa-f:]+\])(:[0-9]+)?(/[A-Za-z0-9._/-]*)?$ ]] ||
    die "ZETIK_EDGE_URL is not the address of Zetik Edge. Example: http://127.0.0.1:4175."
}

# Sets PRINTER_HOST and PRINTER_PORT. The refused text is not shown, because it can be a key.
parse_address() {
  local host="$1" port=9100 byte='(25[0-5]|2[0-4][0-9]|1[0-9]{2}|[1-9]?[0-9])'
  if [[ "$1" == *:* ]]; then
    host="${1%:*}"
    port="${1##*:}"
  fi
  # zetik-edge refuses a host name too. Checked here, the error comes before the key is asked for.
  if ! [[ "${host}" =~ ^(${byte}\.){3}${byte}$ && "${port}" =~ ^[1-9][0-9]{0,4}$ ]] || [ "${port}" -gt 65535 ]; then
    die "This is not a printer address. Give the IPv4 address of the printer, for example 192.168.1.50." \
      "A host name does not work. Add the port only if it is not 9100, for example 192.168.1.50:6101." "${KEY_RULE}"
  fi
  PRINTER_HOST="${host}"
  PRINTER_PORT="${port}"
}

read_key() {
  if [ -z "${ADMIN_KEY}" ]; then
    [ -t 0 ] || die "No admin key. Set ZETIK_ADMIN_KEY, or run the script in a terminal to type the key."
    printf 'The script needs an API key with the admin scope. Create one in the dashboard, under API Keys.\n'
    read -rsp "Zetik Edge admin key (hidden): " ADMIN_KEY || true
    printf '\n'
  fi
  if [[ "${ADMIN_KEY}" == ztk_pair_* ]]; then
    die "This is a pairing key, which is for Odoo. Create an API key with the admin scope in the dashboard, under API Keys."
  fi
  # The key goes into a curl configuration, where a quote or a new line would start another option.
  [[ "${ADMIN_KEY}" =~ ^ztk_[A-Za-z0-9_-]+$ ]] ||
    die "This is not an API key of Zetik Edge. A key starts with ztk_ and has only letters, digits, - and _."
}

# Usage: api GET|POST <path> [<json body>]. Sets API_STATUS and API_BODY.
api() {
  local method="$1" path="$2" body="${3-}" response
  # --disable comes first: a .curlrc can turn on a trace that shows the key. A proxy would see it too.
  local options=(--disable --globoff --silent --show-error --noproxy '*' --connect-timeout 5 --max-time 30
    --request "${method}" --write-out '\n%{http_code}')
  if [ -n "${body}" ]; then
    options+=(--header 'Content-Type: application/json' --data-binary @-)
  fi
  # `ps` shows the arguments of a command, so curl reads the key from a file descriptor.
  if ! response="$(curl "${options[@]}" \
    --config <(printf 'header = "Authorization: Bearer %s"\n' "${ADMIN_KEY}") \
    --url "${EDGE_URL}${path}" <<<"${body}")"; then
    die "Zetik Edge does not answer at ${EDGE_URL}." \
      "Check that it runs, for example with: systemctl status zetik-edge" \
      "If it listens at another address, set ZETIK_EDGE_URL."
  fi
  API_STATUS="${response##*$'\n'}"
  API_BODY="${response%$'\n'*}"
}

# Usage: expect <status> <what was being done>
expect() {
  local message
  case "${API_STATUS}" in
    "$1") return ;;
    401) die "Zetik Edge does not know this key. Check that it was copied whole and that it is not revoked." ;;
    403) die "This key cannot $2. The script needs an API key with the admin scope." ;;
  esac
  message="$(jq -r '.message // empty' 2>/dev/null <<<"${API_BODY}" || true)"
  die "Zetik Edge did not $2 (HTTP ${API_STATUS}${message:+: ${message}})." \
    "Correct the cause, then run the script again. It keeps what is already there."
}

# Only opens a connection. The printer receives no data, so it cannot print anything.
printer_answers() {
  # shellcheck disable=SC2016 # The inner bash expands its own arguments.
  timeout 5 bash -c 'exec 3<>"/dev/tcp/$1/$2"' _ "${PRINTER_HOST}" "${PRINTER_PORT}" 2>/dev/null
}

check_printer() {
  printer_answers ||
    die "The printer does not answer at ${PRINTER_HOST}:${PRINTER_PORT}. Nothing was created. Check that:" \
      "- the printer is turned on and shows no error;" \
      "- the address is the one on the network configuration label of the printer;" \
      "- this machine and the printer are on the same network, or a route exists between them;" \
      "- no firewall blocks TCP port ${PRINTER_PORT}, and raw TCP printing is enabled on the printer."
}

# Sets PRINTER_POOL to the name of the pool that holds the printer.
set_up_printer() {
  local pools registered registered_dpi existing pool_id
  api GET /api/v1/pools
  expect 200 "list the printer pools"
  pools="${API_BODY}"

  registered="$(jq -c --arg host "${PRINTER_HOST}" --argjson port "${PRINTER_PORT}" \
    'first(.[] | .pool.name as $pool | .endpoints[] | select(.host == $host and .port == $port) | {$pool, dpi})' \
    <<<"${pools}")"
  if [ -n "${registered}" ]; then
    PRINTER_POOL="$(jq -r .pool <<<"${registered}")"
    registered_dpi="$(jq -r .dpi <<<"${registered}")"
    if [ -n "${DPI}" ] && [ "${DPI}" != "${registered_dpi}" ]; then
      die "The printer ${PRINTER_HOST}:${PRINTER_PORT} is already registered at ${registered_dpi} dpi, and this script cannot change that." \
        "Run the script again without --dpi to keep it."
    fi
    printf 'The printer %s:%s is already in the pool "%s", at %s dpi.\n' \
      "${PRINTER_HOST}" "${PRINTER_PORT}" "${PRINTER_POOL}" "${registered_dpi}"
    # Not an error: zetik-edge can hold the only connection that a printer accepts.
    printer_answers || printf '%s\n' \
      "It does not answer at the moment. If it is not printing, check that it is turned on and connected."
    return
  fi

  existing="$(jq -c --arg id "${POOL_ID}" --arg name "${POOL_NAME}" \
    'first(.[] | select(.pool.id == $id or .pool.name == $name))' <<<"${pools}")"
  PRINTER_POOL="${POOL_NAME}"
  if [ -n "${existing}" ]; then
    pool_id="$(jq -r .pool.id <<<"${existing}")"
    PRINTER_POOL="$(jq -r .pool.name <<<"${existing}")"
    registered="$(jq -r '.endpoints[0] // empty | "\(.host):\(.port)"' <<<"${existing}")"
    [ -z "${registered}" ] || die "The pool \"${PRINTER_POOL}\" already has a printer at ${registered}." \
      "This script sets up one printer, and Zetik Edge cannot change the address of a registered one." \
      "To remove that printer or to register another one, see https://docs.zetik.io/connect-a-printer/add-a-printer/"
  fi

  check_printer
  if [ -z "${DPI}" ]; then
    DPI=203
    printf 'Registering the printer at 203 dpi. For another resolution, use --dpi 300 or --dpi 600.\n'
  fi

  if [ -z "${existing}" ]; then
    pool_id="${POOL_ID}"
    api POST /api/v1/pools "$(jq -n --arg id "${POOL_ID}" --arg name "${POOL_NAME}" '{$id, $name}')"
    expect 201 "create the printer pool"
  fi
  api POST "/api/v1/pools/${pool_id}/printers" "$(
    jq -n --arg id "${PRINTER_ID}" --arg name "${PRINTER_NAME}" --arg host "${PRINTER_HOST}" \
      --argjson port "${PRINTER_PORT}" --argjson dpi "${DPI}" \
      '{$id, $name, $host, $port, $dpi, protocol: "ZPL", role: "PRIMARY"}'
  )"
  expect 201 "register the printer"
  printf 'The printer %s:%s is registered in the pool "%s".\n' "${PRINTER_HOST}" "${PRINTER_PORT}" "${PRINTER_POOL}"
}

# Sets TEMPLATE_NAME to the name of the template in Zetik Edge, which can differ if it already exists.
set_up_template() {
  local existing template_id="${TEMPLATE_ID}"
  api GET /api/v1/templates
  expect 200 "list the label templates"
  existing="$(jq -c --arg slug "${TEMPLATE_SLUG}" \
    'first(.[] | select(.tenant_id == "tenant-local" and .slug == $slug))' <<<"${API_BODY}")"
  if [ -n "${existing}" ]; then
    template_id="$(jq -r .id <<<"${existing}")"
    TEMPLATE_NAME="$(jq -r .name <<<"${existing}")"
    if [ "$(jq -r .lifecycle_state <<<"${existing}")" = "APPROVED_PROD" ]; then
      printf 'The template "%s" is already approved.\n' "${TEMPLATE_NAME}"
      return
    fi
  else
    api POST /api/v1/templates "$(
      jq -n --arg id "${TEMPLATE_ID}" --arg slug "${TEMPLATE_SLUG}" --arg name "${TEMPLATE_NAME}" '{$id, $slug, $name}'
    )"
    expect 201 "create the label template"
  fi
  # The first activated commit approves the template.
  api POST "/api/v1/templates/${template_id}/commits" "$(
    jq '{ir_payload: ., commit_message: "Parcel label from the Zetik catalog", activate: true}' "${TEMPLATE_FILE}"
  )"
  expect 201 "approve the label template"
  printf 'The template "%s" is approved.\n' "${TEMPLATE_NAME}"
}

DPI=""
ADDRESS=""
ADDRESS_GIVEN=false
OPTIONS_ENDED=false
while [ "$#" -gt 0 ]; do
  if ! "${OPTIONS_ENDED}"; then
    case "$1" in
      -h | --help)
        usage
        exit 0
        ;;
      --dpi)
        case "${2-}" in
          203 | 300 | 600) DPI="$2" ;;
          *) die "--dpi must be 203, 300 or 600." ;;
        esac
        shift 2
        continue
        ;;
      --)
        OPTIONS_ENDED=true
        shift
        continue
        ;;
      # Not shown, because it can be a key.
      -*) die "Unknown option. Run the script with --help to see the options." "${KEY_RULE}" ;;
    esac
  fi
  if "${ADDRESS_GIVEN}"; then
    die "Give one printer address and nothing after it." "${KEY_RULE}"
  fi
  ADDRESS="$1"
  ADDRESS_GIVEN=true
  shift
done

check_tools
check_edge_url
TEMPLATE_FILE="$(find_template)"
if ! "${ADDRESS_GIVEN}"; then
  [ -t 0 ] || die "No printer address. Run the script with --help to see how to give it."
  read -rp "Printer address, for example 192.168.1.50: " ADDRESS || true
fi
parse_address "${ADDRESS}"
read_key
set_up_printer
set_up_template

cat <<EOF

Zetik Edge is ready to print parcel labels.

Next, in the Zetik Edge dashboard:
  1. Open API Keys and click Generate Pairing Key. Copy the key.
Then in Odoo:
  2. Open Zetik Print -> Configuration -> Edge Nodes, create a record, name it, and paste the key.
     Click Pair Edge Node (1-Click), then Sync Pools & Templates.
  3. Open Zetik Print -> Mapping Rules, create the print rule, and name it. Choose the Odoo model
     to print from, when to print, the template "${TEMPLATE_NAME}",
     and the pool "${PRINTER_POOL}".
     Click Load Variables from Template and choose an Odoo field for each variable.
EOF
