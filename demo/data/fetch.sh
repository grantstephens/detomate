#!/usr/bin/env bash
# Download the free network data the demo can use. Everything lands next to this script and is
# gitignored. Usage: demo/data/fetch.sh [--with-x4bnet]
#   iptoasn.com            ASN ranges (public domain)
#   DB-IP Lite country     country per range (CC BY 4.0: credit "IP Geolocation by DB-IP" in anything you ship)
#   RIR delegation files   fallback country per allocation (public); coarser: an LIR's whole allocation
#                          carries one country, e.g. a UK mobile range of an Austrian operator reads AT
#   PeeringDB              network type per ASN (CC0 data, needs only anonymous API access)
#   AWS / Google Cloud / Azure / Oracle Cloud / DigitalOcean / Linode / GitHub Actions / Cloudflare
#                          the providers' own published range lists   hosting prefixes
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
  for a in "$@"; do [ "$a" = -o ] && to_file=1; done
  if [ "$to_file" = 1 ]; then command curl --retry 4 --retry-delay 3 --retry-all-errors "$@"; return; fi
  t=$(mktemp)
  command curl --retry 4 --retry-delay 3 --retry-all-errors -o "$t" "$@"; rc=$?
  [ "$rc" = 0 ] && cat "$t"
  rm -f "$t"
  return "$rc"
}

echo "iptoasn"; curl -fsSL https://iptoasn.com/data/ip2asn-combined.tsv.gz | gunzip > ip2asn-combined.tsv

echo "DB-IP Lite country"
for m in "$(date +%Y-%m)" "$(date -d '1 month ago' +%Y-%m)"; do
  if curl -fsSL "https://download.db-ip.com/free/dbip-country-lite-$m.csv.gz" | gunzip > geo/dbip-country-lite.csv; then break; fi
done

echo "RIR delegations"
for u in ftp.ripe.net/pub/stats/ripencc/delegated-ripencc-extended-latest \
         ftp.arin.net/pub/stats/arin/delegated-arin-extended-latest \
         ftp.apnic.net/pub/stats/apnic/delegated-apnic-extended-latest \
         ftp.lacnic.net/pub/stats/lacnic/delegated-lacnic-extended-latest \
         ftp.afrinic.net/pub/stats/afrinic/delegated-afrinic-extended-latest; do
  curl -fsSL "https://$u" -o "geo/$(basename "$u")"
done

echo "PeeringDB"
curl -fsSL "https://www.peeringdb.com/api/net?depth=0&fields=asn,name,info_type,info_types" -o peeringdb-net.json

echo "provider ranges"
curl -fsSL https://ip-ranges.amazonaws.com/ip-ranges.json \
  | jq -r '(.prefixes[].ip_prefix), (.ipv6_prefixes[].ipv6_prefix)' | sort -u > hosting/aws.txt
curl -fsSL https://www.gstatic.com/ipranges/cloud.json \
  | jq -r '.prefixes[] | (.ipv4Prefix // .ipv6Prefix)' | sort -u > hosting/gcp.txt
{ curl -fsSL https://www.cloudflare.com/ips-v4; echo; curl -fsSL https://www.cloudflare.com/ips-v6; } > hosting/cloudflare.txt
# More providers, each from its own published list. A failed download only costs that provider's
# ranges, so it is a warning here, and the summary at the end lists any that are empty.
optional() { # optional NAME OUTFILE COMMAND...: run COMMAND into OUTFILE; warn and drop the file on failure
  local name=$1 out=$2; shift 2
  if ! "$@" > "$out" 2>/dev/null || [ ! -s "$out" ]; then
    echo "warning: $name ranges not fetched" >&2; rm -f "$out"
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
optional "GitHub Actions" hosting/github-actions.txt sh -c "curl -fsSL https://api.github.com/meta | jq -r '.actions[]' | sort -u"
# Apple publishes its iCloud Private Relay egress ranges for exactly this use. They go in the VPN
# feed (proxy evidence, never bot evidence). A failed download leaves that feed without Apple ranges.
curl -fsSL https://mask-api.icloud.com/egress-ip-ranges.csv -o vpn/apple-egress.csv \
  || { echo "warning: Apple egress list not fetched" >&2; rm -f vpn/apple-egress.csv; }

if [ "${1:-}" = "--with-x4bnet" ]; then
  echo "X4BNet lists (no licence: private testing only)"
  base=https://raw.githubusercontent.com/X4BNet/lists_vpn/main/output
  for f in datacenter vpn; do
    d=hosting; [ "$f" = vpn ] && d=vpn
    { curl -fsSL "$base/$f/ipv4.txt"; echo; curl -fsSL "$base/$f/ipv6.txt"; } > "$d/x4bnet-$f.txt"
  done
fi
wc -l hosting/*.txt vpn/*.txt 2>/dev/null | tail -8
