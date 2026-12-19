#!/usr/bin/env bash
# Download the free network data the demo can use. Everything lands next to this script and is
# gitignored. Usage: demo/data/fetch.sh [--with-x4bnet]
#   iptoasn.com            ASN ranges (public domain)
#   DB-IP Lite country     country per range (CC BY 4.0: credit "IP Geolocation by DB-IP" in anything you ship)
#   RIR delegation files   fallback country per allocation (public); coarser: an LIR's whole allocation
#                          carries one country, e.g. a UK mobile range of an Austrian operator reads AT
#   PeeringDB              network type per ASN (CC0 data, needs only anonymous API access)
#   AWS / Google Cloud / Cloudflare official range lists   hosting prefixes
#   --with-x4bnet          X4BNet/lists_vpn datacenter + VPN lists. That repository carries NO licence:
#                          fetch it for private testing only, never redistribute or bundle it.
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p geo hosting vpn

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
