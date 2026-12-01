"""The shop's data: typed values the core decides with."""

from dataclasses import dataclass, field
from enum import Enum
from typing import Mapping, Tuple


class Method(Enum):
    """How an order is shipped."""

    STANDARD = "standard"
    EXPRESS = "express"
    PICKUP = "pickup"


@dataclass(frozen=True)
class Product:
    sku: str
    name: str
    price_cents: int
    weight_grams: int
    # The catalog's record as it was read, kept only so a log line can show it.
    raw: Mapping[str, object] = field(default_factory=dict, compare=False)


@dataclass(frozen=True)
class Line:
    product: Product
    quantity: int


@dataclass(frozen=True)
class Order:
    lines: Tuple[Line, ...]
    method: Method
    distance_km: int = 0

    def weight_grams(self) -> int:
        return sum(line.product.weight_grams * line.quantity for line in self.lines)

    def subtotal_cents(self) -> int:
        return sum(line.product.price_cents * line.quantity for line in self.lines)
