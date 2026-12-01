"""The warehouse's stock levels, read from a JSON file of SKU to units on hand."""

import json
import os

DEFAULT_PATH = os.path.join(os.path.dirname(__file__), "..", "..", "data", "stock.json")


def stock_level(sku: str, path: str = DEFAULT_PATH) -> int:
    """Units of `sku` on hand; 0 for a SKU the warehouse doesn't list."""
    with open(path, encoding="utf-8") as f:
        levels = json.load(f)
    return int(levels.get(sku, 0))
