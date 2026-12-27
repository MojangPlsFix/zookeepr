import { useState } from 'react';

export function useCart() {
  const [items, setItems] = useState([]);
  const label = items.length + ' items';

  return { items, label, setItems };
}
