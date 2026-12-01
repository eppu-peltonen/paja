import unittest

from shop.core.model import Method, Product
from shop.core.orders import OrderRefused, place_order, total_cents

MUG = Product("MUG", "Mug", 1200, 400)
LAMP = Product("LAMP", "Desk lamp", 4900, 1800)


class Catalog:
    def __init__(self, *products):
        self.products = {p.sku: p for p in products}

    def product(self, sku):
        return self.products.get(sku)


class PlaceOrder(unittest.TestCase):
    def test_an_order_holds_a_line_per_product(self):
        order = place_order(Catalog(MUG, LAMP), [("MUG", 2), ("LAMP", 1)], Method.STANDARD)
        self.assertEqual([(l.product.sku, l.quantity) for l in order.lines],
                         [("MUG", 2), ("LAMP", 1)])

    def test_an_unknown_product_is_refused(self):
        with self.assertRaisesRegex(OrderRefused, "NOPE"):
            place_order(Catalog(MUG), [("NOPE", 1)], Method.STANDARD)

    def test_a_quantity_below_one_is_refused(self):
        with self.assertRaises(OrderRefused):
            place_order(Catalog(MUG), [("MUG", 0)], Method.STANDARD)

    def test_an_empty_order_is_refused(self):
        with self.assertRaises(OrderRefused):
            place_order(Catalog(MUG), [], Method.STANDARD)


class Total(unittest.TestCase):
    def test_the_total_is_the_products_and_the_shipping(self):
        order = place_order(Catalog(MUG), [("MUG", 1)], Method.STANDARD)
        self.assertEqual(total_cents(order), 1200 + 490)


if __name__ == "__main__":
    unittest.main()
