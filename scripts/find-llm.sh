#!/usr/bin/env bash
# find-llm.sh finds OpenAI-compatible model servers on this machine, and in the
# local /24 when --network asks for the sweep. It needs curl, ip and xargs;
# there is no jq.
#
# Two addresses matter. url is the one a person recognises: 127.0.0.1 for a
# server on this machine, the host's own address for one on the network.
# container_url is the one a container can use: 127.0.0.1 inside a container is
# the container itself, so a server on this machine is reached at
# host.docker.internal. reachable says whether the server answers outside
# loopback, that is whether the container can see it at all. scope says how it
# was found: local (this machine) or network (the sweep).
#
# Exit: 0 found, 1 none, 2 error or no curl.
set -uo pipefail

PORTS="11434 1234 8000 8080"
TIMEOUT=1
NETWORK=0
FORMAT=table
PARALLEL=64
CHECK_PORT=""

say() { printf '%s\n' "$*" >&2; }
die() { local code=$1; shift; say "find-llm: $*"; exit "$code"; }

# kind_of_port names the server the port belongs to; a live server on another
# port is reported as plain OpenAI-compatible.
kind_of_port() {
  case $1 in
    11434) printf 'ollama' ;;
    1234) printf 'lmstudio' ;;
    8000) printf 'vllm' ;;
    8080) printf 'llamacpp' ;;
    *) printf 'openai' ;;
  esac
}

# ids_of BODY FIELD prints one value per line.
ids_of() {
  printf '%s\n' "$2" |
    grep -oE "\"$1\"[[:space:]]*:[[:space:]]*\"[^\"]*\"" |
    sed -E "s/^.*\"$1\"[[:space:]]*:[[:space:]]*\"//; s/\"$//"
}

http_body() { curl -fsS --max-time "$TIMEOUT" --connect-timeout "$TIMEOUT" "$1" 2>/dev/null; }

# probe HOST PORT prints "kind<TAB>model,model" for a live server and fails
# otherwise. Success needs HTTP 200 with models in the body: any other answer
# from a port is not a model server.
probe() {
  local host=$1 port=$2 base kind body models
  base="http://$host:$port"
  kind=$(kind_of_port "$port")
  body=$(http_body "$base/v1/models") || body=""
  models=""
  if [[ -n $body ]]; then models=$(ids_of id "$body" | paste -sd, -); fi
  # Ollama also lists its tags, and the names there carry the ":latest" tag.
  if [[ -z $models && $kind == ollama ]]; then
    body=$(http_body "$base/api/tags") || body=""
    if [[ -n $body ]]; then models=$(ids_of name "$body" | paste -sd, -); fi
  fi
  [[ -n $models ]] || return 1
  printf '%s\t%s' "$kind" "$models"
}

# lan_addrs prints every non-loopback IPv4 address of this machine. Used only
# to recognise its own hits in the sweep, not to decide what a container sees.
lan_addrs() {
  ip -4 -o addr show scope global 2>/dev/null |
    awk '{ sub(/\/.*/, "", $4); print $4 }' | sort -u
}

# lan_src is the address the default route uses: the machine's LAN address.
lan_src() {
  local src
  src=$(ip route get 1.1.1.1 2>/dev/null | sed -n 's/.* src \([0-9][0-9.]*\).*/\1/p') || src=""
  printf '%s' "$src"
}

# scan_prefix is the /24 of the address the default route uses.
scan_prefix() {
  local src
  src=$(lan_src)
  [[ -n $src ]] || return 1
  printf '%s' "${src%.*}"
}

# lan_answer PORT prints the LAN address of this machine that answers on PORT.
# Only the default-route address counts: a container reaches this machine
# through it, while tailscale, docker bridges and other global addresses are
# invisible to host.docker.internal. No route means no answer, so a loopback
# server is reported as such.
lan_answer() {
  local addr
  addr=$(lan_src)
  [[ -n $addr ]] || return 1
  probe "$addr" "$1" >/dev/null || return 1
  printf '%s' "$addr"
}

RECORD_FILE=$(mktemp "${TMPDIR:-/tmp}/find-llm.XXXXXX") || die 2 "cannot write a temporary file"
trap 'rm -f -- "$RECORD_FILE"' EXIT

# record URL CONTAINER_URL KIND REACHABLE MODELS LISTEN SCOPE HINT
# read splits on a tab, which bash treats as IFS whitespace and collapses, so
# only the last field may be empty.
record() {
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$1" "$2" "$3" "$4" "$5" "$6" "$7" "$8" >>"$RECORD_FILE"
}

# probe_local checks 127.0.0.1 on every port, then asks whether the same server
# answers on a LAN address of this machine.
probe_local() {
  local port out kind models lan
  for port in $PORTS; do
    out=$(probe 127.0.0.1 "$port") || continue
    kind=${out%%$'\t'*}
    models=${out#*$'\t'}
    if lan=$(lan_answer "$port"); then
      record "http://127.0.0.1:$port/v1" "http://host.docker.internal:$port/v1" \
        "$kind" yes "$models" "$lan" local ""
    else
      record "http://127.0.0.1:$port/v1" "http://host.docker.internal:$port/v1" \
        "$kind" no "$models" "127.0.0.1" local \
        "listens on 127.0.0.1 only: the container cannot see it — start it on 0.0.0.0 (for Ollama OLLAMA_HOST=0.0.0.0) or point at a server on the network"
    fi
  done
}

# own_address IP: true for one of this machine's LAN addresses.
own_address() {
  local addr
  for addr in "${LAN_ADDRS[@]}"; do [[ $addr == "$1" ]] && return 0; done
  return 1
}

scan_one() { # prefix timeout ip port: xargs child, prints one hit
  TIMEOUT=$2
  local ip=$3 port=$4 out
  out=$(probe "$ip" "$port") || return 0
  printf '%s\t%s\t%s\t%s\n' "$ip" "$port" "${out%%$'\t'*}" "${out#*$'\t'}"
}

# probe_network sweeps the /24 in parallel. A hit on this machine's own address
# is either the server probe_local already reported (skip it) or one bound to
# that address alone, which the container reaches at host.docker.internal.
probe_network() {
  local prefix=$1 n ip port kind models
  say "scanning $prefix.0/24 ports $(printf '%s' "$PORTS" | tr ' ' ',') — $PARALLEL at a time, ${TIMEOUT}s each …"
  {
    for n in $(seq 1 254); do
      for port in $PORTS; do printf '%s\t%s\n' "$prefix.$n" "$port"; done
    done
  } |
    xargs -P "$PARALLEL" -n 2 bash "$SELF" --scan-one "$prefix" "$TIMEOUT" |
    sort -t$'\t' -k1,1V -k2,2n |
    while IFS=$'\t' read -r ip port kind models; do
      if own_address "$ip"; then
        grep -q "^http://127\.0\.0\.1:$port/v1"$'\t' "$RECORD_FILE" && continue
        record "http://$ip:$port/v1" "http://host.docker.internal:$port/v1" \
          "$kind" yes "$models" "$ip" network ""
      else
        record "http://$ip:$port/v1" "http://$ip:$port/v1" "$kind" yes "$models" "$ip" network ""
      fi
    done
}

render_table() {
  local url container kind reachable models listen scope hint count=0
  printf '%-34s %-38s %-9s %-9s %-8s %s\n' URL "CONTAINER URL" KIND REACHABLE SCOPE MODELS
  while IFS=$'\t' read -r url container kind reachable models listen scope hint; do
    count=$((count + 1))
    printf '%-34s %-38s %-9s %-9s %-8s %s\n' "$url" "$container" "$kind" "$reachable" "$scope" "$models"
    if [[ -n $hint ]]; then printf '%-34s ! %s\n' "" "$hint"; fi
  done <"$RECORD_FILE"
  ((count > 0)) || say "no model server found"
}

json_str() {
  printf '"%s"' "$(printf '%s' "$1" | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g')"
}

render_json() {
  local url container kind reachable models listen scope hint out="" model models_json reach hint_json
  while IFS=$'\t' read -r url container kind reachable models listen scope hint; do
    models_json=$(printf '%s\n' "$models" | tr ',' '\n' |
      while IFS= read -r model; do
        [[ -n $model ]] && printf '%s,' "$(json_str "$model")"
      done)
    models_json="[${models_json%,}]"
    reach=false
    [[ $reachable == yes ]] && reach=true
    hint_json=""
    if [[ -n $hint ]]; then hint_json=$(printf ',"hint":%s' "$(json_str "$hint")"); fi
    out=${out}${out:+,}$(printf '{"url":%s,"container_url":%s,"kind":%s,"reachable":%s,"models":%s,"listen":%s,"scope":%s%s}' \
      "$(json_str "$url")" "$(json_str "$container")" "$(json_str "$kind")" "$reach" \
      "$models_json" "$(json_str "$listen")" "$(json_str "$scope")" "$hint_json")
  done <"$RECORD_FILE"
  printf '{"servers":[%s]}\n' "$out"
}

render_tsv() {
  local url container kind reachable models listen scope hint
  while IFS=$'\t' read -r url container kind reachable models listen scope hint; do
    printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$url" "$container" "$kind" "$reachable" "$models" "$scope"
  done <"$RECORD_FILE"
}

usage() {
  cat <<'EOF'
Usage: scripts/find-llm.sh [options]

Looks for OpenAI-compatible model servers. Only this machine is probed unless
--network asks for the local /24 sweep. A server is found when GET /v1/models
answers 200 with models (Ollama may answer GET /api/tags instead). The output
names both the address a person uses and the address a container can use.

  --network        also sweep the local /24 (alias: --lan); slow, ~20s per scan
  --local-only     probe this machine only; the default, kept for compatibility
  --ports LIST     ports to probe (default: 11434 1234 8000 8080)
  --timeout SEC    per-request timeout (default: 1)
  --tsv            url, container_url, kind, reachable, models, scope
  --json           {"servers":[{"url","container_url","kind","reachable","models","listen","scope"}]}
  -h, --help       this text

scope is local for a server on this machine and network for one found by the sweep.

Exit codes: 0 servers found, 1 none, 2 error or curl missing.
EOF
}

main() {
  while (($#)); do
    case $1 in
      --network | --lan) NETWORK=1; shift ;;
      --local-only) shift ;;
      --ports)
        [[ $# -ge 2 ]] || die 2 "--ports needs a value"
        PORTS=${2//,/ }
        shift 2
        ;;
      --timeout)
        [[ $# -ge 2 ]] || die 2 "--timeout needs a value"
        TIMEOUT=$2
        shift 2
        ;;
      --tsv) FORMAT=tsv; shift ;;
      --json) FORMAT=json; shift ;;
      --lan-check)
        [[ $# -ge 2 ]] || die 2 "--lan-check needs a port"
        CHECK_PORT=$2
        shift 2
        ;;
      --scan-one) shift; scan_one "$@"; exit 0 ;;
      -h | --help) usage; exit 0 ;;
      *) usage >&2; die 2 "unknown argument: $1" ;;
    esac
  done

  command -v curl >/dev/null 2>&1 || die 2 "curl is required"
  local port
  for port in $PORTS; do [[ $port =~ ^[0-9]+$ ]] || die 2 "--ports wants numbers, got '$port'"; done
  [[ $TIMEOUT =~ ^[0-9]+$ ]] || die 2 "--timeout wants a number, got '$TIMEOUT'"

  if [[ -n $CHECK_PORT ]]; then
    lan_answer "$CHECK_PORT" || exit 1
    printf '\n'
    exit 0
  fi

  mapfile -t LAN_ADDRS < <(lan_addrs)
  probe_local

  if ((NETWORK)); then
    if prefix=$(scan_prefix); then
      probe_network "$prefix"
    else
      say "no LAN address on this machine: only 127.0.0.1 was probed"
    fi
  else
    say "this machine only; add --network to sweep the local /24"
  fi

  case $FORMAT in
    table) render_table ;;
    tsv) render_tsv ;;
    json) render_json ;;
  esac

  [[ -s $RECORD_FILE ]] || exit 1
}

SELF=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)/$(basename -- "${BASH_SOURCE[0]}")
main "$@"
