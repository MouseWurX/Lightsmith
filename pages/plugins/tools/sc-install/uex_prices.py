"""Save UEX's current shop prices for Star Citizen (uexcorp.space API 2.0, public, no key) for TACCO's facts.

Three requests, 20 s apart: item prices, commodity prices and the terminal list. Writes uex/<name>.json.gz beside
this file plus uex/meta.json (game version UEX reports, date). Stops at the first refusal; never retries one.
Prices are community-reported to UEX; facts that use them credit UEX and give each price's date.

    python uex_prices.py
"""
import gzip
import json
import time
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
API = "https://api.uexcorp.space/2.0/"
ASK = ["game_versions", "items_prices_all", "commodities_prices_all", "terminals"]


def main():
    out = HERE / "uex"
    out.mkdir(exist_ok=True)
    meta = {"date": time.strftime("%Y-%m-%d"), "got": []}
    for i, name in enumerate(ASK):
        if i:
            time.sleep(20)
        req = urllib.request.Request(API + name, headers={"User-Agent": "Lightsmith-TACCO/1.0"})
        try:
            with urllib.request.urlopen(req, timeout=60) as r:
                body = r.read()
        except Exception as e:  # a refusal ends the run; it is never retried
            meta["stopped"] = f"{name}: {e}"
            break
        with gzip.open(out / f"{name}.json.gz", "wb") as h:
            h.write(body)
        meta["got"].append([name, len(body)])
        if name == "game_versions":
            meta["live"] = json.loads(body).get("data", {}).get("live")
    (out / "meta.json").write_text(json.dumps(meta, indent=1))
    print(json.dumps(meta))


if __name__ == "__main__":
    main()
