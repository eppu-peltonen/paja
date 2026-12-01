"""Wires the adapters to the core: `python -m shop.app SKU:QTY... [--method express]`."""

import argparse

from shop.adapters.catalog import FileCatalog
from shop.core.model import Method
from shop.core.orders import OrderRefused, place_order, total_cents


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(prog="shop")
    parser.add_argument("items", nargs="+", help="SKU:QUANTITY")
    parser.add_argument("--method", default="standard", choices=[m.value for m in Method])
    parser.add_argument("--distance", type=int, default=0)
    args = parser.parse_args(argv)
    wanted = [(sku, int(qty)) for sku, qty in (item.split(":", 1) for item in args.items)]
    try:
        order = place_order(FileCatalog(), wanted, Method(args.method), args.distance)
    except OrderRefused as err:
        print(f"refused: {err}")
        return 1
    print(f"total: {total_cents(order)} cents")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
