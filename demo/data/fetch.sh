#!/usr/bin/env bash
# Download the free network data the demo can use. Everything lands next to this script and is
# gitignored. Usage: demo/data/fetch.sh [--with-x4bnet | --lists-only]
# --lists-only skips the country and ASN data and fetches just the address lists.
# With FETCH_STRICT set, a provider list that cannot be fetched fails the run instead of being left out.
# GITHUB_TOKEN and PEERINGDB_API_KEY, if set, are sent to their own service: without them the limits
# are per address, and shared build runners often have none left.
# The address lists (hosting/ and vpn/) are watched by .github/workflows/lists.yml: see digest.sh.
#   iptoasn.com            ASN ranges (public domain)
#   DB-IP Lite country     country per range (CC BY 4.0: credit "IP Geolocation by DB-IP" in anything you ship)
#   RIR delegation files   fallback country per allocation (public); coarser: an LIR's whole allocation
#                          carries one country, e.g. a UK mobile range of an Austrian operator reads AT
#   PeeringDB              network type per ASN (CC0 data, needs only anonymous API access)
#   AWS / Google Cloud / Azure / Oracle Cloud / DigitalOcean / Linode / GitHub Actions / Cloudflare
#                          the providers' own published range lists   hosting prefixes
#   Apple iCloud Private Relay (published) and Firefox's built-in VPN (derived)   VPN prefixes
#   --with-x4bnet          X4BNet/lists_vpn datacenter + VPN lists. That repository carries NO licence:
#                          fetch it for private testing only, never redistribute or bundle it.
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p geo hosting vpn

# Release builds run this on a CI runner: a connection cut off mid-download (curl error 18) once failed
# a release, so every download retries. A retry restarts the transfer, so output that goes to a pipe is
# buffered in a temp file first (a retry would otherwise repeat the bytes already sent down the pipe).
curl() {
  local a to_file=0 t rc
  local retry=(--retry 4 --retry-delay 3 --retry-all-errors --retry-max-time 300) # or a long Retry-After hangs the run
  for a in "$@"; do [ "$a" = -o ] && to_file=1; done
  rc=0 # collected with `||`: under `set -e` a bare failure would leave before the message
  if [ "$to_file" = 1 ]; then
    command curl "${retry[@]}" "$@" || rc=$?
  else
    t=$(mktemp)
    command curl "${retry[@]}" -o "$t" "$@" || rc=$?
    [ "$rc" != 0 ] || cat "$t"
    rm -f "$t"
  fi
  if [ "$rc" != 0 ]; then # curl's own error names no address. Only URLs are echoed: a header may hold a token.
    for a in "$@"; do if [[ $a == http* ]]; then echo "fetch failed: $a" >&2; fi; done
  fi
  return "$rc"
}

network_data() {
  echo "iptoasn"; curl -fsSL https://iptoasn.com/data/ip2asn-combined.tsv.gz | gunzip > ip2asn-combined.tsv

  echo "DB-IP Lite country"
  for m in "$(date +%Y-%m)" "$(date -d '1 month ago' +%Y-%m)"; do
    if curl -fsSL "https://download.db-ip.com/free/dbip-country-lite-$m.csv.gz" | gunzip > geo/dbip-country-lite.csv; then break; fi
  done
  if [ ! -s geo/dbip-country-lite.csv ]; then # neither month: country lookups would fall back to the coarser RIR data
    echo "warning: DB-IP country data not fetched" >&2; rm -f geo/dbip-country-lite.csv
    [ -z "${FETCH_STRICT:-}" ] || exit 1
  fi

  echo "RIR delegations"
  for u in ftp.ripe.net/pub/stats/ripencc/delegated-ripencc-extended-latest \
           ftp.arin.net/pub/stats/arin/delegated-arin-extended-latest \
           ftp.apnic.net/pub/stats/apnic/delegated-apnic-extended-latest \
           ftp.lacnic.net/pub/stats/lacnic/delegated-lacnic-extended-latest \
           ftp.afrinic.net/pub/stats/afrinic/delegated-afrinic-extended-latest; do
    curl -fsSL "https://$u" -o "geo/$(basename "$u")"
  done

  echo "PeeringDB"
  local auth=()
  [ -z "${PEERINGDB_API_KEY:-}" ] || auth=(-H "Authorization: Api-Key $PEERINGDB_API_KEY")
  curl -fsSL "${auth[@]}" "https://www.peeringdb.com/api/net?depth=0&fields=asn,name,info_type,info_types" -o peeringdb-net.json
}
[ "${1:-}" = "--lists-only" ] || network_data

echo "provider ranges"
curl -fsSL https://ip-ranges.amazonaws.com/ip-ranges.json \
  | jq -r '(.prefixes[].ip_prefix), (.ipv6_prefixes[].ipv6_prefix)' | sort -u > hosting/aws.txt
curl -fsSL https://www.gstatic.com/ipranges/cloud.json \
  | jq -r '.prefixes[] | (.ipv4Prefix // .ipv6Prefix)' | sort -u > hosting/gcp.txt
{ curl -fsSL https://www.cloudflare.com/ips-v4; echo; curl -fsSL https://www.cloudflare.com/ips-v6; } > hosting/cloudflare.txt
# More providers, each from its own published list. A failed download only costs that provider's
# ranges, so it is a warning here (unless FETCH_STRICT), and the summary at the end lists any that are empty.
optional() { # optional NAME OUTFILE COMMAND...: run COMMAND into OUTFILE; warn and drop the file on failure
  local name=$1 out=$2; shift 2
  if ! "$@" > "$out" || [ ! -s "$out" ]; then
    echo "warning: $name ranges not fetched" >&2; rm -f "$out"
    [ -z "${FETCH_STRICT:-}" ] || exit 1
  fi
}
azure() { # Azure's Service Tags file has a dated URL, found on the download page (which wants browser-like headers)
  local page url
  page=$(curl -fsSL -A 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/150 Safari/537.36' \
    -H 'Accept: text/html' -H 'Accept-Language: en-US,en;q=0.9' 'https://www.microsoft.com/en-us/download/details.aspx?id=56519')
  url=$(grep -oE 'https://download\.microsoft\.com/download/[^" \\]*ServiceTags_Public_[0-9]+\.json' <<<"$page" | head -1)
  [ -n "$url" ] && curl -fsSL "$url" | jq -r '.values[] | select(.name == "AzureCloud") | .properties.addressPrefixes[]' | sort -u
}
optional Azure hosting/azure.txt azure
optional "Oracle Cloud" hosting/oracle.txt sh -c "curl -fsSL https://docs.oracle.com/iaas/tools/public_ip_ranges.json | jq -r '.regions[].cidrs[].cidr' | sort -u"
optional DigitalOcean hosting/digitalocean.csv curl -fsSL https://digitalocean.com/geo/google.csv
optional Linode hosting/linode.csv curl -fsSL https://geoip.linode.com/
github_actions() {
  local auth=()
  [ -z "${GITHUB_TOKEN:-}" ] || auth=(-H "Authorization: Bearer $GITHUB_TOKEN")
  curl -fsSL "${auth[@]}" https://api.github.com/meta | jq -r '.actions[]' | sort -u
}
optional "GitHub Actions" hosting/github-actions.txt github_actions
# The VPN feed is proxy evidence, never bot evidence. Apple publishes its iCloud Private Relay egress
# ranges for exactly this use.
optional "Apple Private Relay" vpn/apple-egress.csv curl -fsSL https://mask-api.icloud.com/egress-ip-ranges.csv
# Firefox's built-in VPN exits through Fastly (AS54113), which otherwise reads as a datacentre. There
# is no published list, so it is derived from the registries. IPv4: what Fastly announces inside
# address space registered to Mozilla (ARIN org MOZIL-1, RIPE maintainer us-mozilla-1-mnt). IPv6: the
# RIPE block named for the VPN.
firefox_vpn() {
  local arin ripe fastly
  arin=$(curl -fsSL -H 'Accept: application/json' https://whois.arin.net/rest/org/MOZIL-1/nets) || return
  ripe=$(curl -fsSL -H 'Accept: application/json' 'https://rest.db.ripe.net/search.json?inverse-attribute=mnt-by&query-string=us-mozilla-1-mnt&type-filter=inetnum&type-filter=inet6num&flags=no-filtering&flags=no-referenced') || return
  fastly=$(curl -fsSL 'https://stat.ripe.net/data/announced-prefixes/data.json?resource=AS54113') || return
  # On stdin: Fastly's answer is too long to pass as an argument.
  jq -rn '
    def ip4: split(".") | map(tonumber) | reduce .[] as $o (0; . * 256 + $o);
    def attr($name): [.attributes.attribute[] | select(.name == $name) | .value];
    input as $arin | input as $ripe | input as $fastly
    | $ripe.objects.object as $objects
    | ([$arin.nets.netRef[] | [."@startAddress", ."@endAddress"]]
       + [$objects[] | select(.type == "inetnum") | ."primary-key".attribute[0].value | split(" - ")]
       | map(select(.[0] | contains(":") | not) | map(ip4))) as $mozilla
    | [$fastly.data.prefixes[].prefix
       | select(contains(":") | not)
       | . as $prefix
       | (split("/") | {from: (.[0] | ip4), size: pow(2; 32 - (.[1] | tonumber))}) as $p
       | select(any($mozilla[]; .[0] <= $p.from and $p.from + $p.size - 1 <= .[1]))
       | $prefix] as $v4
    | [$objects[] | select(.type == "inet6num" and (attr("netname") | index("MOZILLA-FIREFOX-VPN")))
       | ."primary-key".attribute[0].value] as $v6
    | if ($v4 | length) == 0 or ($v6 | length) == 0 then error("no Firefox VPN ranges") else $v4 + $v6 | .[] end' \
    <<<"$arin $ripe $fastly"
}
optional "Firefox VPN" vpn/firefox-vpn.txt firefox_vpn

if [ "${1:-}" = "--with-x4bnet" ]; then
  echo "X4BNet lists (no licence: private testing only)"
  base=https://raw.githubusercontent.com/X4BNet/lists_vpn/main/output
  for f in datacenter vpn; do
    d=hosting; [ "$f" = vpn ] && d=vpn
    { curl -fsSL "$base/$f/ipv4.txt"; echo; curl -fsSL "$base/$f/ipv6.txt"; } > "$d/x4bnet-$f.txt"
  done
fi
wc -l hosting/*.txt vpn/*.txt 2>/dev/null | tail -8
