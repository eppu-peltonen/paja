"""The product catalog, read from a JSON file: the core's `Catalog`."""

import json
import os
from typing import Dict, Optional

from shop.core.model import Product

DEFAULT_PATH = os.path.join(os.path.dirname(__file__), "..", "..", "data", "catalog.json")


def parse_product(record: Dict[str, object]) -> Product:
    """One catalog record as a Product; a record missing a field is a ValueError."""
    try:
        return Product(
            sku=str(record["sku"]),
            name=str(record["name"]),
            price_cents=int(record["price"]),
            weight_grams=int(record["weight"]),
            raw=dict(record),
        )
    except (KeyError, TypeError, ValueError) as err:
        raise ValueError(f"catalog record {record!r} is not a product: {err}") from err


class FileCatalog:
    def __init__(self, path: str = DEFAULT_PATH):
        with open(path, encoding="utf-8") as f:
            records = json.load(f)
        self._products = {p.sku: p for p in map(parse_product, records)}

    def product(self, sku: str) -> Optional[Product]:
        return self._products.get(sku)
