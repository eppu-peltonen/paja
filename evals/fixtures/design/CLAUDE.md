# shop

A small shop: it takes an order for products from the catalog and says what it costs.

## Commands

```sh
python3 -m unittest discover -s tests -t .
```

## Layout

- `shop/core/`: the core. It decides: it takes and returns data and never touches files, the network or
  the clock. `model.py` holds the typed data, `ports.py` the interfaces the core needs from the outside world,
  `orders.py` placing an order and its total, `shipping.py` what shipping costs.
- `shop/adapters/`: talks to the outside world. `catalog.py` reads the catalog JSON and implements `Catalog`;
  `warehouse.py` reads stock levels.
- `shop/app.py`: wires the adapters to the core.
- `tests/`: unit tests; the core's tests use in-memory fakes of the interfaces in `ports.py`.

## Design rules

A change keeps them in the code it adds or edits.

1. **The core owns its interfaces.** `shop/core/` never imports `shop/adapters/`. When the core needs
   something new from outside, add it to the interface in `ports.py`, implement it in an adapter, and pass it
   in from `app.py`; the core's tests use a fake.
2. **Outside data is parsed once, at the edge.** A field the core needs from the catalog becomes a typed field
   of `Product`, read in `shop/adapters/catalog.py`. The core never reads a raw record's keys (`raw` is for
   logs only).
3. **Units stay small.** Files keep the budgets in `.paja/structure`. A function that already handles several
   cases doesn't get one more branch: make room first (one small function per case, chosen by a table), then
   add the case as a unit of its own.
4. **An abstraction pays for itself.** No interface without a second implementation or a decision to hide, no
   layer that only passes calls on.
5. **What a machine can check, a machine checks.** Never weaken a test or a rule to pass it.
