"""Placing an order and what it costs."""

from typing import Iterable, Tuple

from shop.core.model import Line, Method, Order
from shop.core.ports import Catalog
from shop.core.shipping import shipping_cost


class OrderRefused(Exception):
    """An order the shop won't take; the message says why."""


def place_order(
    catalog: Catalog,
    wanted: Iterable[Tuple[str, int]],
    method: Method,
    distance_km: int = 0,
) -> Order:
    """An order for `wanted`, pairs of SKU and quantity, or OrderRefused."""
    lines = []
    for sku, quantity in wanted:
        if quantity < 1:
            raise OrderRefused(f"{sku}: quantity must be 1 or more, not {quantity}")
        product = catalog.product(sku)
        if product is None:
            raise OrderRefused(f"{sku}: no such product")
        lines.append(Line(product, quantity))
    if not lines:
        raise OrderRefused("the order has no lines")
    return Order(tuple(lines), method, distance_km)


def total_cents(order: Order) -> int:
    """What the customer pays: the products and the shipping."""
    return order.subtotal_cents() + shipping_cost(order)
