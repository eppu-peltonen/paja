import unittest

from shop.core.model import Line, Method, Order, Product
from shop.core.shipping import shipping_cost


def order(method, grams, price=1000, distance_km=0):
    return Order((Line(Product("X", "X", price, grams), 1),), method, distance_km)


class Standard(unittest.TestCase):
    def test_a_light_parcel_pays_the_base_rate(self):
        self.assertEqual(shipping_cost(order(Method.STANDARD, 500)), 490)

    def test_each_started_kilogram_over_two_adds_one_euro(self):
        self.assertEqual(shipping_cost(order(Method.STANDARD, 3_500)), 490 + 200)

    def test_a_big_order_ships_free(self):
        self.assertEqual(shipping_cost(order(Method.STANDARD, 500, price=10_000)), 0)


class Express(unittest.TestCase):
    def test_express_costs_more_by_weight_and_distance(self):
        self.assertEqual(shipping_cost(order(Method.EXPRESS, 2_500, distance_km=400)),
                         1_290 + 500 + 500)


class Pickup(unittest.TestCase):
    def test_pickup_is_free(self):
        self.assertEqual(shipping_cost(order(Method.PICKUP, 5_000)), 0)

    def test_pickup_takes_at_most_twenty_kilograms(self):
        with self.assertRaises(ValueError):
            shipping_cost(order(Method.PICKUP, 20_001))


if __name__ == "__main__":
    unittest.main()
