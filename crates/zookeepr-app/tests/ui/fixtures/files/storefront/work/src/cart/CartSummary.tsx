// The box at the end of the cart.
import { useCart } from './useCart';

export function CartSummary() {
  const { items, label, discount } = useCart();

  if (items.length === 0) {
    return <p>Your cart is empty.</p>;
  }

  return (
    <section className="summary">
      <h2>Summary</h2>
      {discount && <p>Discount: {discount}</p>}
      <p>Total: {label}</p>
    </section>
  );
}
