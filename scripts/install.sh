#!/usr/bin/env bash
# RustSpace installer: one command, idempotent, no prompts unless --configure.
#
# Writes a host-local token file, a compose override (.rustspace-install.yml)
# that pins loopback ports and the skill mounts, then builds, indexes, starts
# and verifies the stack. Everything that is not the result goes to stderr;
# with --json stdout carries exactly one JSON object.
set -euo pipefail

ROOT=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
OVERRIDE="$ROOT/.rustspace-install.yml"

SKILLS_ARG=""
MCP_PORT=8081
DASH_PORT=7788
TOKEN_FILE="$ROOT/.env"
ROTATE=0
START=1
JSON=0
DRY=0
CONFIGURE=0
CONFIGURED=()
LLM_PROVIDER=""
LLM_KEY_ARG=""
LLM_KEY_FLAG=0
LLM_MODEL_ARG=""
LLM_URL_ARG=""
LLM_PROTOCOL_ARG=""
LLM_PROTOCOL=""
LLM_URL=""
LLM_MODEL=""
LLM_SCAN_NETWORK=0

# Provider presets in menu order: name, label, protocol, address, default model.
# A local address is only the proposed default: the server may run on this host
# (host.docker.internal, compose maps host-gateway) or on the network, so the
# wizard asks. The container's own 127.0.0.1 is not the host.
LLM_PRESETS=(openai anthropic gemini mistral deepseek openrouter groq xai
  together fireworks ollama lmstudio vllm llamacpp custom none)
LLM_LABELS=(OpenAI Anthropic "Google Gemini" Mistral DeepSeek OpenRouter Groq
  xAI Together Fireworks "Ollama (local)" "LM Studio (local)" "vLLM (local)"
  "llama.cpp server (local)" "Custom URL" "Do not use")

say() { printf '%s\n' "$*" >&2; }

usage() {
  cat <<'EOF'
Usage: scripts/install.sh [options]

  --skills-dir DIR    skill root(s) to index; comma-separated list
                      (default: every existing one of ~/.agents/skills,
                      ~/.claude/skills, ~/.local/optional-skills; falls back to
                      fixtures/demo-skills in this repository)
  --mcp-port N        host port for MCP on 127.0.0.1 (default: 8081)
  --dashboard-port N  host port for the dashboard on 127.0.0.1 (default: 7788)
  --token-file PATH   where to keep the MCP token (default: .env in this
                      repository; inside the repo the name must start with .env)
  --configure         ask for skill roots, ports, token, dashboard basic auth,
                      LLM, embeddings, cloud and RUSTSPACE_W_LEX before
                      installing; the cloud URL is the address of your server
                      that speaks the OpenSpace cloud API, and live mode needs
                      it; answers go to the token file, Enter keeps the current
                      value, '-' clears a secret. Needs a TTY: without one it
                      exits 2 and changes nothing.
  --llm-provider NAME pick the chat endpoint without a terminal: openai,
                      anthropic, gemini, mistral, deepseek, openrouter, groq,
                      xai, together, fireworks, ollama, lmstudio, vllm,
                      llamacpp, custom, auto or none; the address, protocol
                      and default model come from the preset, none removes
                      the LLM settings. auto scans this machine for a server
                      the container can reach (scripts/find-llm.sh; add
                      --llm-scan-network for the local /24) and takes the
                      first: Ollama, LM Studio, vLLM, llama.cpp, then anything
                      OpenAI-compatible. Works with --llm-key, --llm-model and
                      --llm-url.
  --llm-key KEY       key for --llm-provider (local servers need none). A flag
                      shows up in ps and shell history: prefer the
                      RUSTSPACE_LLM_KEY environment variable, which this
                      script accepts when the flag is absent. The value is
                      never printed.
  --llm-model NAME    model for --llm-provider (default: the preset's, or the
                      first the server reports; required for a local server
                      and for auto)
  --llm-url URL       address of the server, with any --llm-provider: it
                      replaces the preset's address and skips the auto scan
                      (required with custom).
                      A 127.0.0.1 or localhost address is written to the
                      service as http://host.docker.internal:<port>, because
                      inside the container 127.0.0.1 is the container.
  --llm-protocol P    openai or anthropic, only with --llm-provider custom
  --llm-scan-network  let --llm-provider auto and menu item 0 sweep the local
                      /24 as well; without it only this machine is probed
  --rotate-token      generate a new token instead of keeping the one in the file
  --no-start          prepare and index, but do not start the service
  --json              print exactly one JSON object on stdout
  --dry-run           show the plan and exit 0 without changing anything
  -h, --help          this text

Exit codes: 0 ok, 1 usage or check failure, 2 missing prerequisite,
3 health timeout.
EOF
}

json_str() {
  local s=$1
  s=${s//\\/\\\\}
  s=${s//\"/\\\"}
  s=${s//$'\n'/\\n}
  printf '"%s"' "$s"
}

json_list() {
  local out="" item
  for item in "$@"; do
    out=${out:+$out,}$(json_str "$item")
  done
  printf '[%s]' "$out"
}

die() { local code=$1; shift; say "error: $*"; exit "$code"; }

fail() {
  local code=$1 step=$2 msg=$3
  if (( JSON )); then
    printf '{"ok":false,"step":%s,"error":%s,"code":%s}\n' \
      "$(json_str "$step")" "$(json_str "$msg")" "$code"
  fi
  say "error: $msg"
  exit "$code"
}

parse_args() {
  while (($#)); do
    case "$1" in
      --skills-dir) [[ $# -ge 2 ]] || die 1 "--skills-dir needs a value"; SKILLS_ARG=$2; shift 2 ;;
      --mcp-port) [[ $# -ge 2 ]] || die 1 "--mcp-port needs a value"; MCP_PORT=$2; shift 2 ;;
      --dashboard-port) [[ $# -ge 2 ]] || die 1 "--dashboard-port needs a value"; DASH_PORT=$2; shift 2 ;;
      --token-file) [[ $# -ge 2 ]] || die 1 "--token-file needs a value"; TOKEN_FILE=$2; shift 2 ;;
      --rotate-token) ROTATE=1; shift ;;
      --configure) CONFIGURE=1; shift ;;
      --llm-provider) [[ $# -ge 2 ]] || die 1 "--llm-provider needs a value"; LLM_PROVIDER=$2; shift 2 ;;
      --llm-key) [[ $# -ge 2 ]] || die 1 "--llm-key needs a value"; LLM_KEY_ARG=$2; LLM_KEY_FLAG=1; shift 2 ;;
      --llm-model) [[ $# -ge 2 ]] || die 1 "--llm-model needs a value"; LLM_MODEL_ARG=$2; shift 2 ;;
      --llm-url) [[ $# -ge 2 ]] || die 1 "--llm-url needs a value"; LLM_URL_ARG=$2; shift 2 ;;
      --llm-protocol) [[ $# -ge 2 ]] || die 1 "--llm-protocol needs a value"; LLM_PROTOCOL_ARG=$2; shift 2 ;;
      --llm-scan-network) LLM_SCAN_NETWORK=1; shift ;;
      --no-start) START=0; shift ;;
      --json) JSON=1; shift ;;
      --dry-run) DRY=1; shift ;;
      -h | --help) usage; exit 0 ;;
      *) usage >&2; die 1 "unknown argument: $1" ;;
    esac
  done
}

check_port() {
  local name=$1 value=$2
  [[ $value =~ ^[0-9]+$ ]] || die 1 "$name must be a number, got '$value'"
  (( value >= 1 && value <= 65535 )) || die 1 "$name out of range: $value"
}

# skills_dir_check rejects what would break the .env line or the quoted YAML
# above it: a real path never holds these.
skills_dir_check() {
  local shown=$1
  case $shown in
    *$'\n'* | *$'\r'* | *'"'*) ;;
    *) return 0 ;;
  esac
  shown=${shown//$'\n'/\\n}
  shown=${shown//$'\r'/\\r}
  die 1 "a skills directory cannot contain a newline, a carriage return or a double quote: '$shown' would break .env and the compose override; nothing was changed"
}

add_skill_dir() {
  local abs
  skills_dir_check "$1"
  abs=$(cd -- "$1" && pwd -P)
  SKILLS_DIRS+=("$abs")
  SKILLS_LIST=${SKILLS_LIST:+$SKILLS_LIST,}$abs
}

resolve_skills() {
  local dir
  SKILLS_LIST=""
  SKILLS_DIRS=()
  if [[ -n $SKILLS_ARG ]]; then
    local IFS=,
    for dir in $SKILLS_ARG; do
      [[ -n $dir ]] || continue
      skills_dir_check "$dir"
      [[ -d $dir ]] || die 1 "skills directory not found: $dir"
      add_skill_dir "$dir"
    done
    unset IFS
  else
    # Default: the user's own skill roots, first existing wins the list order.
    for dir in "${HOME:-}/.agents/skills" "${HOME:-}/.claude/skills" "${HOME:-}/.local/optional-skills"; do
      [[ -d $dir ]] && add_skill_dir "$dir"
    done
    ((${#SKILLS_DIRS[@]} > 0)) || add_skill_dir "$ROOT/fixtures/demo-skills"
  fi
}

check_token_path() {
  if [[ $TOKEN_FILE != /* ]]; then
    TOKEN_FILE="$ROOT/$TOKEN_FILE"
  fi
  local parent base
  parent=$(dirname -- "$TOKEN_FILE")
  base=$(basename -- "$TOKEN_FILE")
  parent=$(cd -- "$parent" 2>/dev/null && pwd -P || printf '%s' "$parent")
  TOKEN_FILE="$parent/$base"
  case "$TOKEN_FILE" in
    "$ROOT"/*)
      [[ $base == .env* ]] ||
        die 1 "token file inside the repository must be named .env* (got $base)"
      ;;
  esac
}

preflight() {
  command -v docker >/dev/null 2>&1 ||
    die 2 "docker is required. Alternative without containers: cargo build --release && RUSTSPACE_MCP_TOKEN=<token> ./target/release/rustspace serve"
  docker compose version >/dev/null 2>&1 ||
    die 2 "docker compose is required (docker compose version failed). Alternative: cargo build --release && RUSTSPACE_MCP_TOKEN=<token> ./target/release/rustspace serve"
  docker info >/dev/null 2>&1 ||
    die 2 "the docker daemon is not reachable; start docker or install from source with cargo"
  command -v curl >/dev/null 2>&1 ||
    die 2 "curl is required for the health and MCP checks"
  [[ -f $ROOT/compose.yml ]] || die 2 "compose.yml not found in $ROOT"
}

compose_project() {
  local name
  name=$(docker compose -f "$ROOT/compose.yml" config --format json 2>/dev/null |
    grep -m1 -o '"name":[[:space:]]*"[^"]*"' |
    sed 's/.*"name":[[:space:]]*"//; s/"$//') || true
  if [[ -z ${name:-} ]]; then
    name=$(basename -- "$ROOT" | tr '[:upper:]' '[:lower:]' | tr -cd 'a-z0-9_-')
  fi
  printf '%s' "$name"
}

compose() {
  # --env-file: the token file feeds ${...} interpolation in compose.yml, so
  # configured LLM and embedding settings win over its empty defaults.
  docker compose --env-file "$TOKEN_FILE" -f "$ROOT/compose.yml" -f "$OVERRIDE" "$@"
}

# Last value of NAME in the token file, quotes stripped; empty when absent.
read_var() {
  [[ -f $TOKEN_FILE ]] || return 0
  local value
  value=$(grep -E "^$1=" "$TOKEN_FILE" | tail -n 1 | cut -d= -f2- | tr -d '\r' || true)
  value=${value%\"}; value=${value#\"}
  value=${value%\'}; value=${value#\'}
  printf '%s' "$value"
}

# Replace the NAME= line or append it; every other line of the file survives.
write_var() {
  local dir tmp
  dir=$(dirname -- "$TOKEN_FILE")
  mkdir -p -- "$dir"
  if [[ ! -f $TOKEN_FILE ]]; then
    (umask 077 && : >"$TOKEN_FILE")
  fi
  tmp=$(mktemp "$dir/.rustspace-env.XXXXXX")
  chmod 600 "$tmp"
  K=$1 V=$2 awk '
    BEGIN { k = ENVIRON["K"] "="; v = ENVIRON["V"]; done = 0 }
    index($0, k) == 1 { if (!done) { print k v; done = 1 } next }
    { print }
    END { if (!done) print k v }
  ' "$TOKEN_FILE" >"$tmp"
  chmod 600 "$tmp"
  mv -f -- "$tmp" "$TOKEN_FILE"
}

existing_token() { read_var RUSTSPACE_MCP_TOKEN; }

# One question: the prompt goes to stderr so --json stdout stays parseable.
# A secret is read without echo, so no terminal log keeps it.
ask() {
  printf '%s%s: ' "$1" "${2:+ [$2]}" >&2
  if [[ ${3-} == secret ]]; then
    IFS= read -rs ANSWER || die 2 "--configure: input ended before every question was answered"
    printf '\n' >&2
    return 0
  fi
  IFS= read -r ANSWER || die 2 "--configure: input ended before every question was answered"
}

# Store NAME=value when the answer changes anything; a value is never echoed.
keep() {
  local name=$1 cur=$2 answer=$3 value
  if [[ -z $answer ]]; then
    value=$cur
    if [[ -z $value ]]; then
      value=${4-}
    fi
  else
    value=$answer
  fi
  if [[ $value == "$cur" || -z $value ]]; then
    return 0
  fi
  write_var "$name" "$value"
  CONFIGURED+=("$name")
  say "wrote $name to $TOKEN_FILE"
}

# Interactive setup: every question keeps the current value on Enter, and an
# empty first answer means "leave it unset" where there is nothing to keep.
# llm_preset: protocol|url|default model for a provider preset; local servers
# have no model. A local address is the one a person uses, 127.0.0.1 by
# default; llm_service_url turns it into the address the container needs.
llm_preset() {
  case $1 in
    openai)     printf 'openai|https://api.openai.com/v1|gpt-6.3-astra' ;;
    anthropic)  printf 'anthropic|https://api.anthropic.com/v1|claude-sonnet-4.6' ;;
    gemini)     printf 'openai|https://generativelanguage.googleapis.com/v1beta/openai|gemini-3.8-flash' ;;
    mistral)    printf 'openai|https://api.mistral.ai/openai/v1|mistral-small-latest' ;;
    deepseek)   printf 'openai|https://api.deepseek.com|deepseek-flash' ;;
    openrouter) printf 'openai|https://openrouter.ai/api/v1|anthropic/claude-sonnet-4.5' ;;
    groq)       printf 'openai|https://api.groq.com/openai/v1|openai/gpt-oss-120b' ;;
    xai)        printf 'openai|https://api.x.ai/v1|grok-4.7' ;;
    together)   printf 'openai|https://api.together.ai/v1|MiniMaxAI/MiniMax-M3.1-Flash' ;;
    fireworks)  printf 'openai|https://api.fireworks.ai/inference/v1|accounts/fireworks/models/glm-5p3-flash' ;;
    ollama)     printf 'openai|http://127.0.0.1:11434/v1|' ;;
    lmstudio)   printf 'openai|http://127.0.0.1:1234/v1|' ;;
    vllm)       printf 'openai|http://127.0.0.1:8000/v1|' ;;
    llamacpp)   printf 'openai|http://127.0.0.1:8080/v1|' ;;
    *) return 1 ;;
  esac
}

# llm_local means "the model runs next to this machine": no key, and the
# address must be rewritten for the container.
llm_local() {
  case $1 in
    ollama | lmstudio | vllm | llamacpp | auto) return 0 ;;
  esac
  return 1
}

# llm_url_norm drops trailing slashes; llm_url_valid wants http(s) and a host.
llm_url_norm() {
  local url=${1%/}
  while [[ $url == */ ]]; do url=${url%/}; done
  printf '%s' "$url"
}

llm_url_valid() { [[ $1 =~ ^https?://[^/[:space:]]+ ]]; }

# llm_service_url rewrites a loopback address to the one a container can use:
# 127.0.0.1 inside the container is the container itself, not this machine.
llm_service_url() {
  local url=$1 scheme rest host path port
  scheme=${url%%://*}
  rest=${url#*://}
  host=${rest%%/*}
  path=${rest#"$host"}
  case $host in
    127.0.0.1 | 127.0.0.1:* | localhost | localhost:* | 0.0.0.0 | 0.0.0.0:* | "[::1]" | "[::1]":*) ;;
    *) printf '%s' "$url"; return 0 ;;
  esac
  port=""
  if [[ $host == *:* ]]; then port=${host##*:}; fi
  if [[ -z $port ]]; then
    case $scheme in https) port=443 ;; *) port=80 ;; esac
  fi
  printf '%s://host.docker.internal:%s%s' "$scheme" "$port" "$path"
}

# llm_warn_loopback warns when a loopback address answers nowhere else: the
# container then cannot see the server. It is a warning, not a refusal.
llm_warn_loopback() {
  local url=$1 host port answer
  host=${url#*://}
  host=${host%%/*}
  case $host in 127.0.0.1 | 127.0.0.1:* | localhost | localhost:*) ;; *) return 0 ;; esac
  port=""
  if [[ $host == *:* ]]; then port=${host##*:}; fi
  [[ -n $port ]] || port=80
  answer=$(bash "$ROOT/scripts/find-llm.sh" --lan-check "$port" 2>/dev/null) || answer=""
  [[ -z $answer ]] || return 0
  say "warning: $url answers on loopback only; the container cannot see it —"
  say "  start the server on 0.0.0.0 (for Ollama OLLAMA_HOST=0.0.0.0) or point at a server on the network"
}

# llm_scan [network] fills LLM_SCAN with the servers find-llm.sh found, one
# record per entry: url, container_url, kind, reachable, models, scope. This
# machine only unless the argument is network or --llm-scan-network was given.
llm_scan() {
  local mode=${1:-} out line
  if [[ -z $mode ]]; then
    mode=local
    [[ $LLM_SCAN_NETWORK == 1 ]] && mode=network
  fi
  LLM_SCAN=()
  if [[ $mode == network ]]; then
    out=$(bash "$ROOT/scripts/find-llm.sh" --tsv --network) || true
  else
    out=$(bash "$ROOT/scripts/find-llm.sh" --tsv --local-only) || true
  fi
  while IFS= read -r line; do
    [[ -n $line ]] || continue
    LLM_SCAN+=("$line")
  done <<<"$out"
  ((${#LLM_SCAN[@]} > 0))
}

# llm_auto_pick prints "url<TAB>model" of the best reachable server: this
# machine first, then the LAN by address, and on one address by kind.
llm_auto_pick() {
  local scan=--local-only
  [[ $LLM_SCAN_NETWORK == 1 ]] && scan=--network
  bash "$ROOT/scripts/find-llm.sh" --tsv "$scan" | awk -F'\t' '
    $4 != "yes" { next }
    {
      host = $1
      sub(/^[a-zA-Z]+:\/\//, "", host)
      sub(/[:/].*/, "", host)
      origin = ($6 == "local") ? 0 : 1
      split(host, oct, ".")
      ip = sprintf("%03d%03d%03d%03d", oct[1], oct[2], oct[3], oct[4])
      if (origin == 0) ip = "000000000000"
      rank = 5
      if ($3 == "ollama") rank = 1
      else if ($3 == "lmstudio") rank = 2
      else if ($3 == "vllm") rank = 3
      else if ($3 == "llamacpp") rank = 4
      printf "%d\t%s\t%d\t%s\t%s\n", origin, ip, rank, $1, $5
    }' | sort -t$'\t' -k1,1n -k2,2 -k3,3n | head -n 1 | cut -f4,5
}

llm_url_label() {
  case $1 in
    ollama) printf 'Ollama URL' ;;
    lmstudio) printf 'LM Studio URL' ;;
    vllm) printf 'vLLM URL' ;;
    llamacpp) printf 'llama.cpp URL' ;;
    *) printf 'LLM URL' ;;
  esac
}

valid_llm_name() {
  local name=$1 p
  [[ $name == auto ]] && return 0
  for p in "${LLM_PRESETS[@]}"; do [[ $p == "$name" ]] && return 0; done
  return 1
}

llm_menu() {
  local i n name proto url model
  say "  0) Find local model servers — probes this machine"
  for i in "${!LLM_PRESETS[@]}"; do
    n=$((i + 1))
    name=${LLM_PRESETS[$i]}
    case $name in
      custom) say "  $n) ${LLM_LABELS[$i]} — asks for the address, protocol and model" ;;
      none) say "  $n) ${LLM_LABELS[$i]} — removes the four LLM lines" ;;
      *)
        IFS='|' read -r proto url model <<<"$(llm_preset "$name")"
        say "  $n) ${LLM_LABELS[$i]} — $url ($proto, model ${model:-ask})"
        ;;
    esac
  done
}

# remove_var NAME drops every NAME= line from the file, atomically.
remove_var() {
  local name=$1 tmp
  [[ -f $TOKEN_FILE ]] || return 0
  tmp=$(mktemp "$(dirname -- "$TOKEN_FILE")/.rustspace-env.XXXXXX")
  grep -vE "^$name=" "$TOKEN_FILE" >"$tmp" || true
  chmod 600 "$tmp"
  mv -f -- "$tmp" "$TOKEN_FILE"
}

llm_store() {  # protocol url model key; url is the one the person gave
  local service_url
  service_url=$(llm_service_url "$2")
  write_var RUSTSPACE_LLM_PROTOCOL "$1"
  write_var RUSTSPACE_LLM_URL "$service_url"
  write_var RUSTSPACE_LLM_MODEL "$3"
  write_var RUSTSPACE_LLM_KEY "$4"
  CONFIGURED+=(RUSTSPACE_LLM_PROTOCOL RUSTSPACE_LLM_URL RUSTSPACE_LLM_MODEL RUSTSPACE_LLM_KEY)
  say "wrote the LLM endpoint: $1 $service_url, model ${3:-unset}${4:+, key set}"
  if [[ $service_url != "$2" ]]; then
    say "  $2 is loopback; the container reaches this machine at $service_url"
  fi
}

llm_clear() {
  local name had=0
  for name in RUSTSPACE_LLM_PROTOCOL RUSTSPACE_LLM_URL RUSTSPACE_LLM_MODEL RUSTSPACE_LLM_KEY; do
    if [[ -n $(read_var "$name") ]]; then had=1; fi
    remove_var "$name"
  done
  if ((had)); then
    CONFIGURED+=(RUSTSPACE_LLM_CLEARED)
    say "cleared the LLM settings"
  else
    say "no LLM settings to clear"
  fi
}

# choose_scan_llm offers the servers find-llm.sh reported. A server the
# container cannot reach is listed but not selectable. Returns 1 to go back.
choose_scan_llm() {
  local i pick url container_url kind reachable models scope model first
  if ! llm_scan; then
    say "no model server answered on this machine: start one (Ollama, LM Studio,"
    say "vLLM, llama.cpp), type its address with m, or scan the local network with n"
  fi
  while :; do
    if ((${#LLM_SCAN[@]} > 0)); then
      say "model servers found:"
      for i in "${!LLM_SCAN[@]}"; do
        IFS=$'\t' read -r url container_url kind reachable models scope <<<"${LLM_SCAN[$i]}"
        if [[ $reachable == yes ]]; then
          say "  $((i + 1))) $url ($kind) — models: ${models:-none named}"
        else
          say "  $((i + 1))) $url ($kind) — models: ${models:-none named} — the container cannot reach it"
        fi
      done
    fi
    say "  m) type an address, n) scan the local network, 0) back to the provider list"
    ask "Server (number, m, n, or 0)" ""
    case $ANSWER in
      '' | 0) return 1 ;;
      n | N)
        say "scanning the local network: this takes up to half a minute"
        if ! llm_scan network; then
          say "no model server answered on the network"
          llm_scan local || true
        fi
        continue
        ;;
      m | M)
        while :; do
          ask "LLM URL" ""
          url=$(llm_url_norm "$ANSWER")
          if llm_url_valid "$url"; then break; fi
          say "an address starts with http:// or https:// and names a host, for example http://127.0.0.1:11434/v1"
        done
        llm_warn_loopback "$url"
        models=""
        break
        ;;
    esac
    if [[ $ANSWER =~ ^[0-9]+$ ]] && ((ANSWER >= 1 && ANSWER <= ${#LLM_SCAN[@]})); then
      pick=${LLM_SCAN[$((ANSWER - 1))]}
      IFS=$'\t' read -r url container_url kind reachable models scope <<<"$pick"
      if [[ $reachable != yes ]]; then
        say "$url answers on loopback only, so the container cannot reach it:"
        say "  start the server on 0.0.0.0 (for Ollama OLLAMA_HOST=0.0.0.0), pick a server on the network, or use m"
        continue
      fi
      break
    fi
    say "expected a server number, m, n, or 0"
  done
  first=${models%%,*}
  while :; do
    ask "LLM model" "$first"
    model=${ANSWER:-$first}
    [[ -n $model ]] && break
    say "a local provider needs the name of a loaded model, for example llama3.2"
  done
  llm_store openai "$url" "$model" ""
}

choose_llm() {
  local choice name proto url model key cur cur_key label candidate
  say "LLM provider for the chat endpoint (Enter keeps the current settings):"
  say "  The four local presets ask for the server address: 127.0.0.1 on this"
  say "  machine, the server's own address on the network, or 15 for anything"
  say "  else. 0 scans for servers that are already running."
  llm_menu
  while :; do
    ask "LLM provider (number or name)" ""
    if [[ -z $ANSWER ]]; then return 0; fi
    choice=$ANSWER
    if [[ $choice == 0 ]]; then
      if choose_scan_llm; then return 0; fi
      llm_menu
      continue
    fi
    if [[ $choice =~ ^[0-9]+$ ]] && ((choice >= 1 && choice <= ${#LLM_PRESETS[@]})); then
      name=${LLM_PRESETS[choice - 1]}
      break
    fi
    if valid_llm_name "$choice"; then name=$choice; break; fi
    say "expected a number from 0 to ${#LLM_PRESETS[@]} or a provider name"
  done
  if [[ $name == none ]]; then llm_clear; return 0; fi
  if [[ $name == custom ]]; then
    while :; do
      ask "LLM URL" "$(read_var RUSTSPACE_LLM_URL)"
      if [[ -n $ANSWER ]]; then url=$(llm_url_norm "$ANSWER"); break; fi
      say "an address is required"
    done
    llm_warn_loopback "$url"
    while :; do
      ask "LLM protocol (openai or anthropic)" "$(read_var RUSTSPACE_LLM_PROTOCOL)"
      proto=${ANSWER:-openai}
      if [[ $proto == openai || $proto == anthropic ]]; then break; fi
      say "expected openai or anthropic"
    done
    while :; do
      ask "LLM model" "$(read_var RUSTSPACE_LLM_MODEL)"
      if [[ -n $ANSWER ]]; then model=$ANSWER; break; fi
      say "a model name is required"
    done
  else
    IFS='|' read -r proto url model <<<"$(llm_preset "$name")"
    if llm_local "$name"; then
      label=$(llm_url_label "$name")
      while :; do
        ask "$label" "$url"
        candidate=$(llm_url_norm "${ANSWER:-$url}")
        if llm_url_valid "$candidate"; then
          url=$candidate
          break
        fi
        say "an address starts with http:// or https:// and names a host, for example http://127.0.0.1:11434/v1"
      done
      llm_warn_loopback "$url"
    fi
    if [[ -z $model ]]; then cur=$(read_var RUSTSPACE_LLM_MODEL); else cur=$model; fi
    while :; do
      ask "LLM model" "$cur"
      model=${ANSWER:-$cur}
      if [[ -n $model ]]; then break; fi
      say "a local provider needs the name of a loaded model, for example llama3.2; enter it"
    done
  fi
  cur_key=$(read_var RUSTSPACE_LLM_KEY)
  case $name in
    ollama | lmstudio | vllm | llamacpp) ask "LLM key (empty for a local server)" "${cur_key:+Enter keeps current}" secret ;;
    *) ask "LLM key" "${cur_key:+Enter keeps current}" secret ;;
  esac
  key=$cur_key
  if [[ -n $ANSWER ]]; then key=$ANSWER; fi
  llm_store "$proto" "$url" "$model" "$key"
}

# llm_resolve turns --llm-* flags into LLM_PROTOCOL/LLM_URL/LLM_MODEL, writing nothing.
llm_resolve() {
  [[ -n $LLM_PROVIDER ]] || return 0
  local model
  if [[ $LLM_PROVIDER == none ]]; then
    LLM_PROTOCOL=none
    return 0
  fi
  if [[ $LLM_PROVIDER == auto ]]; then
    # auto names no address: it takes the first reachable server the finder
    # reports, unless --llm-url says where to look.
    LLM_PROTOCOL=openai
    if [[ -n $LLM_URL_ARG ]]; then
      [[ -n $LLM_MODEL_ARG ]] ||
        die 1 "--llm-provider auto with --llm-url needs --llm-model: the name of the loaded model"
      LLM_URL=$(llm_url_norm "$LLM_URL_ARG")
      LLM_MODEL=$LLM_MODEL_ARG
      return 0
    fi
    local picked
    picked=$(llm_auto_pick) || picked=""
    [[ -n $picked ]] ||
      die 1 "no local model server answered on this machine; add --llm-scan-network to sweep the LAN, or pass --llm-url and --llm-model to name the endpoint"
    LLM_URL=${picked%%$'\t'*}
    picked=${picked#*$'\t'}
    LLM_MODEL=${LLM_MODEL_ARG:-${picked%%,*}}
    return 0
  fi
  if [[ $LLM_PROVIDER == custom ]]; then
    [[ -n $LLM_URL_ARG ]] || die 1 "--llm-provider custom needs --llm-url"
    [[ -n $LLM_MODEL_ARG ]] || die 1 "--llm-provider custom needs --llm-model"
    LLM_PROTOCOL=${LLM_PROTOCOL_ARG:-openai}
    LLM_URL=$(llm_url_norm "$LLM_URL_ARG")
    LLM_MODEL=$LLM_MODEL_ARG
  else
    IFS='|' read -r LLM_PROTOCOL LLM_URL model <<<"$(llm_preset "$LLM_PROVIDER")"
    LLM_URL=$(llm_url_norm "${LLM_URL_ARG:-$LLM_URL}")
    LLM_MODEL=${LLM_MODEL_ARG:-$model}
  fi
  case $LLM_PROTOCOL in
    openai | anthropic) ;;
    *) die 1 "--llm-protocol must be openai or anthropic, got '$LLM_PROTOCOL'" ;;
  esac
  if [[ -z $LLM_MODEL ]] && llm_local "$LLM_PROVIDER"; then
    die 1 "a local provider needs --llm-model: the name of the loaded model, for example llama3.2"
  fi
}

llm_apply() {
  [[ -n $LLM_PROVIDER ]] || return 0
  if [[ $LLM_PROVIDER == none ]]; then llm_clear; return 0; fi
  llm_store "$LLM_PROTOCOL" "$LLM_URL" "$LLM_MODEL" "$LLM_KEY_ARG"
}

configure() {
  local cur
  say "interactive configuration: Enter keeps the current value"

  ask "Skill directories (comma-separated)" "$SKILLS_LIST"
  if [[ -n $ANSWER && $ANSWER != "$SKILLS_LIST" ]]; then
    SKILLS_ARG=$ANSWER
    resolve_skills
    say "skills: $SKILLS_LIST"
  fi

  while :; do
    ask "MCP port" "$MCP_PORT"
    if [[ -z $ANSWER ]]; then break; fi
    if [[ $ANSWER =~ ^[0-9]+$ ]] && ((ANSWER >= 1 && ANSWER <= 65535)); then
      MCP_PORT=$ANSWER
      break
    fi
    say "expected a port number from 1 to 65535"
  done
  while :; do
    ask "Dashboard port" "$DASH_PORT"
    if [[ -z $ANSWER ]]; then break; fi
    if [[ $ANSWER =~ ^[0-9]+$ ]] && ((ANSWER >= 1 && ANSWER <= 65535)); then
      DASH_PORT=$ANSWER
      break
    fi
    say "expected a port number from 1 to 65535"
  done
  if [[ $MCP_PORT == "$DASH_PORT" ]]; then
    die 1 "the MCP and dashboard ports must differ"
  fi

  cur=$(existing_token)
  if [[ -n $cur ]]; then
    ask "MCP token ('new' replaces it)" "Enter keeps current"
    if [[ $ANSWER == new ]]; then ROTATE=1; fi
  else
    say "no token in $TOKEN_FILE: a new one will be generated"
  fi

  cur=$(read_var RUSTSPACE_DASHBOARD_AUTH)
  while :; do
    ask "Dashboard basic auth user:password ('-' disables)" "${cur:+Enter keeps current}" secret
    if [[ -z $ANSWER || $ANSWER == - ]]; then break; fi
    if [[ $ANSWER == [!:]* && $ANSWER == *:* && $ANSWER != *: ]]; then break; fi
    say "expected user:password with a non-empty user and password"
  done
  if [[ $ANSWER == - ]]; then
    if [[ -n $cur ]]; then
      write_var RUSTSPACE_DASHBOARD_AUTH ""
      CONFIGURED+=(RUSTSPACE_DASHBOARD_AUTH)
      say "cleared RUSTSPACE_DASHBOARD_AUTH"
    fi
  else
    keep RUSTSPACE_DASHBOARD_AUTH "$cur" "$ANSWER"
  fi

  if [[ -z $LLM_PROVIDER ]]; then choose_llm; fi

  cur=$(read_var EMBEDDING_BASE_URL)
  ask "Embeddings URL (empty means unused)" "$cur"
  keep EMBEDDING_BASE_URL "$cur" "$ANSWER"
  cur=$(read_var EMBEDDING_MODEL)
  ask "Embeddings model" "$cur"
  keep EMBEDDING_MODEL "$cur" "$ANSWER"
  cur=$(read_var EMBEDDING_API_KEY)
  ask "Embeddings key" "${cur:+Enter keeps current}" secret
  keep EMBEDDING_API_KEY "$cur" "$ANSWER"

  cur=$(read_var RUSTSPACE_CLOUD_URL)
  ask "Cloud URL (address of your server that speaks the OpenSpace cloud API)" "$cur"
  keep RUSTSPACE_CLOUD_URL "$cur" "$ANSWER"
  cur=$(read_var RUSTSPACE_CLOUD_API_KEY)
  ask "Cloud API key (empty is allowed)" "${cur:+Enter keeps current}" secret
  keep RUSTSPACE_CLOUD_API_KEY "$cur" "$ANSWER"
  cur=$(read_var RUSTSPACE_CLOUD_AGENT_NAME)
  ask "Cloud agent name" "$cur"
  keep RUSTSPACE_CLOUD_AGENT_NAME "$cur" "$ANSWER"
  cur=$(read_var RUSTSPACE_CLOUD_MODE)
  while :; do
    ask "Cloud mode (off or live)" "${cur:-off}"
    if [[ -z $ANSWER ]]; then
      ANSWER=${cur:-off}
      break
    fi
    if [[ $ANSWER == off || $ANSWER == live ]]; then break; fi
    say "expected off or live"
  done
  keep RUSTSPACE_CLOUD_MODE "$cur" "$ANSWER" off
  # live mode has no endpoint of its own: the address must come from the answers.
  if [[ $(read_var RUSTSPACE_CLOUD_MODE) == live && -z $(read_var RUSTSPACE_CLOUD_URL) ]]; then
    say "cloud mode is live but no address is set"
    ask "Cloud URL (required in live mode)" ""
    keep RUSTSPACE_CLOUD_URL "" "$ANSWER"
  fi
  if [[ $(read_var RUSTSPACE_CLOUD_MODE) == live && -z $(read_var RUSTSPACE_CLOUD_URL) ]]; then
    write_var RUSTSPACE_CLOUD_MODE off
    say "cloud left off: live mode needs the address of your own server"
  fi

  cur=$(read_var RUSTSPACE_W_LEX)
  while :; do
    ask "Lexical weight RUSTSPACE_W_LEX (0-1)" "${cur:-0.1}"
    if [[ -z $ANSWER ]]; then
      ANSWER=${cur:-0.1}
      break
    fi
    if [[ $ANSWER =~ ^(0(\.[0-9]+)?|1(\.0*)?)$ ]]; then break; fi
    say "expected a number from 0 to 1"
  done
  keep RUSTSPACE_W_LEX "$cur" "$ANSWER" 0.1

  if ((${#CONFIGURED[@]} > 0)); then
    say "configured: ${CONFIGURED[*]}"
  else
    say "configuration unchanged"
  fi
}

new_token() {
  if command -v openssl >/dev/null 2>&1; then
    openssl rand -hex 24
  else
    od -An -tx1 -N24 /dev/urandom | tr -d ' \n'
  fi
}

plan() {
  local token_state="will be generated"
  local old
  old=$(existing_token)
  if (( ! ROTATE )) && [[ -n $old ]]; then
    token_state="reused from existing file"
  fi
  {
    echo "RustSpace install plan (nothing is changed by --dry-run):"
    echo "  repo:            $ROOT"
    echo "  compose project: $PROJECT"
    local i
    for i in "${!SKILLS_DIRS[@]}"; do
      if ((i == 0)); then
        echo "  skills:          ${SKILLS_DIRS[$i]}"
      else
        echo "                   ${SKILLS_DIRS[$i]}"
      fi
    done
    echo "  mcp:             127.0.0.1:$MCP_PORT -> container 8081"
    echo "  dashboard:       127.0.0.1:$DASH_PORT -> container 7788"
    echo "  token file:      $TOKEN_FILE ($token_state, mode 600)"
    echo "  override file:   $OVERRIDE"
    if [[ $LLM_PROVIDER == none ]]; then
      echo "  llm:             none, the four RUSTSPACE_LLM_* lines are removed"
    elif [[ -n $LLM_PROVIDER ]]; then
      local key_state="no key"
      if llm_local "$LLM_PROVIDER" && [[ -z $LLM_KEY_ARG ]]; then
        key_state="no key needed for a local server"
      elif [[ -n $LLM_KEY_ARG ]]; then
        key_state="key set, not printed"
      fi
      local service_url
      service_url=$(llm_service_url "$LLM_URL")
      echo "  llm:             protocol $LLM_PROTOCOL, url $LLM_URL,"
      echo "                   model ${LLM_MODEL:-unset} ($key_state)"
      if [[ $LLM_PROVIDER == auto ]]; then
        local scan_state=local
        ((LLM_SCAN_NETWORK)) && scan_state=network
        echo "                   scan: $scan_state (auto takes the first reachable server;"
        echo "                   --llm-scan-network adds the local /24)"
      fi
      if [[ $service_url != "$LLM_URL" ]]; then
        echo "                   the container gets $service_url"
        echo "                   (127.0.0.1 in a container is the container itself)"
      fi
    fi
    echo "  steps:           write token file, write override, compose build,"
    echo "                   rustspace index, compose up -d, health wait <=120s,"
    echo "                   health/search/MCP checks"
    if (( ! START )); then
      echo "  --no-start:      service is prepared and indexed but not started"
    fi
    if (( CONFIGURE )); then
      echo "  --configure:     not asked, --dry-run stops first; the real run asks"
      echo "                   for skills, ports, token, dashboard auth, LLM,"
      echo "                   embeddings, OpenSpace and RUSTSPACE_W_LEX"
    fi
  } >&2
  if (( JSON )); then
    local steps
    steps=$(printf '%s\n' \
      "write token file $TOKEN_FILE" \
      "write $OVERRIDE" \
      "docker compose -f compose.yml -f .rustspace-install.yml build" \
      "docker compose ... run --rm rustspace rustspace index" \
      "docker compose ... up -d" \
      "wait for health on http://127.0.0.1:$DASH_PORT/api/v1/health (<=120s)" \
      "check search via rustspace search --json" \
      "check MCP initialize on http://127.0.0.1:$MCP_PORT/mcp")
    local out="" line
    while IFS= read -r line; do
      out=${out:+$out,}$(json_str "$line")
    done <<<"$steps"
    local llm_json=null
    if [[ $LLM_PROVIDER == none ]]; then
      llm_json='{"provider":"none","cleared":true}'
    elif [[ -n $LLM_PROVIDER ]]; then
      local key_set=false key_required
      if [[ -n $LLM_KEY_ARG ]]; then key_set=true; fi
      if llm_local "$LLM_PROVIDER"; then key_required=false; else key_required=true; fi
      local scan_json=""
      if [[ $LLM_PROVIDER == auto ]]; then
        local scan_state=local
        ((LLM_SCAN_NETWORK)) && scan_state=network
        scan_json=$(printf ',"scan":%s' "$(json_str "$scan_state")")
      fi
      llm_json=$(printf '{"provider":%s,"protocol":%s,"url":%s,"container_url":%s,"model":%s,"key_required":%s,"key_set":%s%s}' \
        "$(json_str "$LLM_PROVIDER")" "$(json_str "$LLM_PROTOCOL")" \
        "$(json_str "$LLM_URL")" "$(json_str "$(llm_service_url "$LLM_URL")")" \
        "$(json_str "$LLM_MODEL")" "$key_required" "$key_set" "$scan_json")
    fi
    printf '{"ok":true,"dry_run":true,"mcp_url":%s,"dashboard_url":%s,"token_file":%s,"token_env":"RUSTSPACE_MCP_TOKEN","skills_dirs":%s,"compose_project":%s,"llm":%s,"plan":[%s]}\n' \
      "$(json_str "http://127.0.0.1:$MCP_PORT/mcp")" \
      "$(json_str "http://127.0.0.1:$DASH_PORT/")" \
      "$(json_str "$TOKEN_FILE")" \
      "$(json_list "${SKILLS_DIRS[@]}")" \
      "$(json_str "$PROJECT")" "$llm_json" "$out"
  fi
  exit 0
}

write_token_file() {
  local dir tmp
  dir=$(dirname -- "$TOKEN_FILE")
  mkdir -p -- "$dir"
  tmp=$(mktemp "$dir/.rustspace-env.XXXXXX")
  chmod 600 "$tmp"
  if [[ -f $TOKEN_FILE ]]; then
    grep -vE '^(RUSTSPACE_MCP_TOKEN|SKILLS_DIR|RUSTSPACE_MCP_ALLOWED_HOSTS)=' "$TOKEN_FILE" >"$tmp" || true
  fi
  {
    printf 'RUSTSPACE_MCP_TOKEN=%s\n' "$TOKEN"
    printf 'SKILLS_DIR=%s\n' "$SKILLS_LIST"
    printf 'RUSTSPACE_MCP_ALLOWED_HOSTS=localhost:%s,127.0.0.1:%s\n' "$MCP_PORT" "$MCP_PORT"
  } >>"$tmp"
  chmod 600 "$tmp"
  mv -f -- "$tmp" "$TOKEN_FILE"
}

write_override() {
  local i target dirs mounts="" nl=""
  dirs=""
  for i in "${!SKILLS_DIRS[@]}"; do
    local dir=${SKILLS_DIRS[$i]}
    if ((i == 0)); then target=/skills; else target="/skills-$i"; fi
    mounts+="$nl      - \"$dir:$target:ro\""
    nl=$'\n'
    dirs=${dirs:+$dirs,}$target
  done
  cat >"$OVERRIDE" <<EOF
# Generated by scripts/install.sh. Do not edit; re-run the installer instead.
# The compose project keeps its own container name and publishes loopback-only
# host ports, so a production container named "rustspace" is left untouched.
services:
  rustspace:
    container_name: rustspace-install-$PROJECT
    ports: !override
      - "127.0.0.1:$MCP_PORT:8081"
      - "127.0.0.1:$DASH_PORT:7788"
    volumes:
$mounts
    env_file: !override
      - path: $TOKEN_FILE
        required: true
    environment:
      RUSTSPACE_DIRS: "$dirs"
      RUSTSPACE_MCP_ALLOWED_HOSTS: "localhost:$MCP_PORT,127.0.0.1:$MCP_PORT"
EOF
}

wait_health() {
  local deadline=$((SECONDS + 120)) code
  say "waiting for health on 127.0.0.1:$DASH_PORT (up to 120s)"
  while ((SECONDS < deadline)); do
    code=$(curl -s -o /dev/null -w '%{http_code}' --max-time 3 \
      "http://127.0.0.1:$DASH_PORT/api/v1/health" || true)
    if [[ $code == 200 ]]; then
      HEALTH_CODE=200
      return 0
    fi
    sleep 1
  done
  compose ps >&2 || true
  compose logs --tail=30 rustspace >&2 || true
  fail 3 health "the dashboard health endpoint did not return 200 within 120s"
}

check_search() {
  local out hits
  out=$(compose exec -T rustspace rustspace search "python test design" --json)
  hits=$(printf '%s' "$out" | sed -n 's/.*"count":\([0-9]\+\).*/\1/p')
  [[ -n $hits ]] || fail 1 search "search returned no parseable count: $out"
  ((hits > 0)) || fail 1 search "search for 'python test design' returned no results"
  SEARCH_HITS=$hits
}

check_mcp() {
  local body code
  body='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"rustspace-install","version":"1"}}}'
  code=$(printf 'header = "Authorization: Bearer %s"\n' "$TOKEN" |
    curl -sS -o /dev/null -w '%{http_code}' --max-time 10 \
      --config - \
      -H 'Content-Type: application/json' \
      -H 'Accept: application/json, text/event-stream' \
      --data "$body" "$MCP_URL" 2>/dev/null) ||
    fail 1 mcp "MCP initialize request to $MCP_URL failed"
  [[ $code == 200 ]] || fail 1 mcp "MCP initialize returned HTTP $code"
  MCP_CODE=200
}

next_steps() {
  NEXT_STEPS=(
    "OpenCode: add to opencode.json under \"mcp\": {\"rustspace\": {\"type\": \"remote\", \"url\": \"$MCP_URL\", \"headers\": {\"Authorization\": \"Bearer <RUSTSPACE_MCP_TOKEN>\"}}} and restart opencode."
    "Claude Code: claude mcp add --transport http rustspace $MCP_URL --header \"Authorization: Bearer <RUSTSPACE_MCP_TOKEN>\""
    "Generic MCP client: POST to $MCP_URL with headers Authorization: Bearer <RUSTSPACE_MCP_TOKEN>, Accept: application/json, text/event-stream, Content-Type: application/json. The token is in $TOKEN_FILE (variable RUSTSPACE_MCP_TOKEN)."
  )
}

summary() {
  echo "RustSpace is ready."
  echo "  MCP:        $MCP_URL"
  echo "  Dashboard:  http://127.0.0.1:$DASH_PORT/"
  echo "  Token file: $TOKEN_FILE (RUSTSPACE_MCP_TOKEN, mode 600; value not printed)"
  echo "  Skills:     $SKILLS_INDEXED indexed from $SKILLS_LIST"
  if ((START)); then
    echo "  Checks:     health $HEALTH_CODE, search $SEARCH_HITS hits, MCP initialize $MCP_CODE"
  else
    echo "  Checks:     not started (--no-start); run 'docker compose -f compose.yml -f .rustspace-install.yml up -d'"
  fi
  echo "  Compose:    project $PROJECT, container rustspace-install-$PROJECT"
  echo "Next steps:"
  local step
  for step in "${NEXT_STEPS[@]}"; do
    echo "  - $step"
  done
}

emit_json() {
  local health_json=null mcp_json=null steps="" step configured=""
  if ((START)); then
    health_json=$(printf '{"url":%s,"status":%s}' \
      "$(json_str "http://127.0.0.1:$DASH_PORT/api/v1/health")" "$HEALTH_CODE")
    mcp_json=$(printf '{"url":%s,"status":%s}' "$(json_str "$MCP_URL")" "$MCP_CODE")
  fi
  for step in "${NEXT_STEPS[@]}"; do
    steps=${steps:+$steps,}$(json_str "$step")
  done
  # Names only: a configured secret never reaches stdout.
  configured="[]"
  if ((${#CONFIGURED[@]} > 0)); then
    configured=$(json_list "${CONFIGURED[@]}")
  fi
  printf '{"ok":true,"mcp_url":%s,"dashboard_url":%s,"token_file":%s,"token_env":"RUSTSPACE_MCP_TOKEN","skills_indexed":%s,"skills_dirs":%s,"health":%s,"mcp":%s,"compose_project":%s,"configured":%s,"next_steps":[%s]}\n' \
    "$(json_str "$MCP_URL")" \
    "$(json_str "http://127.0.0.1:$DASH_PORT/")" \
    "$(json_str "$TOKEN_FILE")" \
    "$SKILLS_INDEXED" \
    "$(json_list "${SKILLS_DIRS[@]}")" \
    "$health_json" "$mcp_json" \
    "$(json_str "$PROJECT")" "$configured" "$steps"
}

main() {
  parse_args "$@"
  if ((CONFIGURE)) && [[ ! -t 0 ]]; then
    die 2 "--configure needs an interactive terminal: stdin is not a TTY. Set the values in $TOKEN_FILE or pass flags instead; nothing was changed."
  fi
  if ((LLM_KEY_FLAG)); then
    say "warning: --llm-key puts the key in ps and shell history; RUSTSPACE_LLM_KEY in the environment is safer"
  fi
  if [[ -n $LLM_PROVIDER ]]; then
    valid_llm_name "$LLM_PROVIDER" || die 1 "unknown --llm-provider '$LLM_PROVIDER'; expected one of: ${LLM_PRESETS[*]} auto"
    # The environment beats a flag only because a flag is not given here.
    [[ -n $LLM_KEY_ARG ]] || LLM_KEY_ARG=${RUSTSPACE_LLM_KEY:-}
  elif [[ -n $LLM_URL_ARG$LLM_PROTOCOL_ARG$LLM_KEY_ARG$LLM_MODEL_ARG ]]; then
    die 1 "--llm-key, --llm-model, --llm-url and --llm-protocol need --llm-provider"
  fi
  check_port --mcp-port "$MCP_PORT"
  check_port --dashboard-port "$DASH_PORT"
  check_token_path
  resolve_skills
  llm_resolve
  if ((CONFIGURE)) && ((!DRY)); then
    configure
  fi
  if [[ $MCP_PORT == "$DASH_PORT" ]]; then
    die 1 "the MCP and dashboard ports must differ"
  fi
  preflight
  PROJECT=$(compose_project)
  MCP_URL="http://127.0.0.1:$MCP_PORT/mcp"

  if ((DRY)); then
    plan
  fi

  llm_apply

  # Any token already in the file is kept: a configured client would break on a
  # replacement. A new one is generated only when there is none or --rotate-token.
  local old_token
  old_token=$(existing_token)
  if ((ROTATE)) || [[ -z $old_token ]]; then
    TOKEN=$(new_token)
  else
    TOKEN=$old_token
  fi

  say "writing token file $TOKEN_FILE"
  write_token_file
  say "writing $OVERRIDE"
  write_override

  say "building image"
  compose build 1>&2
  say "indexing skills"
  local index_out
  index_out=$(compose run --rm rustspace rustspace index)
  SKILLS_INDEXED=$(printf '%s' "$index_out" | sed -n 's/.*"scanned"[[:space:]]*:[[:space:]]*\([0-9]\+\).*/\1/p' | head -n 1)
  [[ -n ${SKILLS_INDEXED:-} ]] || SKILLS_INDEXED=0

  HEALTH_CODE=""
  MCP_CODE=""
  if ((START)); then
    say "starting service"
    compose up -d
    wait_health
    check_search
    check_mcp
  fi

  MCP_URL="http://127.0.0.1:$MCP_PORT/mcp"
  next_steps
  if ((JSON)); then
    emit_json
  else
    summary
  fi
}

main "$@"
