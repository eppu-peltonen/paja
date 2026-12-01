"""What shipping an order costs."""

from shop.core.model import Method, Order

FREE_ABOVE_CENTS = 10_000


def shipping_cost(order: Order) -> int:
    """Shipping for `order`, in cents."""
    weight = order.weight_grams()
    if order.method is Method.STANDARD:
        if order.subtotal_cents() >= FREE_ABOVE_CENTS:
            return 0
        cost = 490
        if weight > 2_000:
            cost += 100 * ((weight - 2_000 + 999) // 1_000)
        return cost
    elif order.method is Method.EXPRESS:
        cost = 1_290
        if weight > 1_000:
            cost += 250 * ((weight - 1_000 + 999) // 1_000)
        if order.distance_km > 300:
            cost += 500
        return cost
    elif order.method is Method.PICKUP:
        if weight > 20_000:
            raise ValueError("pickup takes at most 20 kg")
        return 0
    raise ValueError(f"no shipping for {order.method}")
