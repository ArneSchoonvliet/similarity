// Two components with different logic that share pasted code. The fetch effect is a function
// of its own and is reported as a duplicate function. The pagination footer is part of each
// component's JSX; the components are too different to match as a whole, so the footer is
// reported under "Duplicate Code Blocks".

import { useEffect, useMemo, useState } from "react";

export function OrdersTable({ customerId, pageSize }: { customerId: string; pageSize: number }) {
  const [orders, setOrders] = useState<Order[]>([]);
  const [page, setPage] = useState(0);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const controller = new AbortController();
    setError(null);
    fetch(`/api/customers/${customerId}/orders?page=${page}`, { signal: controller.signal })
      .then(async (response) => {
        if (!response.ok) {
          throw new Error(`Request failed with status ${response.status}`);
        }
        const body = await response.json();
        if (!Array.isArray(body.items)) {
          throw new Error("Unexpected response shape");
        }
        setOrders(body.items);
      })
      .catch((e) => setError(e instanceof Error ? e.message : String(e)));
    return () => controller.abort();
  }, [customerId, page]);

  const totals = useMemo(() => {
    const byStatus = new Map<string, number>();
    for (const order of orders) {
      byStatus.set(order.status, (byStatus.get(order.status) ?? 0) + order.amount);
    }
    return [...byStatus.entries()].sort((a, b) => b[1] - a[1]);
  }, [orders]);

  return (
    <section>
      <h2>Orders</h2>
      {error != null && <p className="error">{error}</p>}
      <table>
        <tbody>
          {orders.map((order) => (
            <tr key={order.id}>
              <td>{order.number}</td>
              <td>{order.status}</td>
              <td>{order.amount.toFixed(2)}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <ul className="totals">
        {totals.map(([status, amount]) => (
          <li key={status}>
            {status}: {amount.toFixed(2)}
          </li>
        ))}
      </ul>
      <footer className="pagination">
        <button type="button" disabled={page === 0} onClick={() => setPage(0)}>
          First
        </button>
        <button type="button" disabled={page === 0} onClick={() => setPage(page - 1)}>
          Previous
        </button>
        <span className="pagination-label">
          Page {page + 1}
        </span>
        <button
          type="button"
          disabled={orders.length < pageSize}
          onClick={() => setPage(page + 1)}
        >
          Next
        </button>
      </footer>
    </section>
  );
}

export function TicketList({ teamId, pageSize, onOpen }: TicketListProps) {
  const [tickets, setTickets] = useState<Ticket[]>([]);
  const [page, setPage] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");

  useEffect(() => {
    const controller = new AbortController();
    setError(null);
    fetch(`/api/teams/${teamId}/tickets?page=${page}`, { signal: controller.signal })
      .then(async (response) => {
        if (!response.ok) {
          throw new Error(`Request failed with status ${response.status}`);
        }
        const body = await response.json();
        if (!Array.isArray(body.items)) {
          throw new Error("Unexpected response shape");
        }
        setTickets(body.items);
      })
      .catch((e) => setError(e instanceof Error ? e.message : String(e)));
    return () => controller.abort();
  }, [teamId, page]);

  const visible = tickets.filter((ticket) =>
    ticket.title.toLowerCase().includes(query.trim().toLowerCase()),
  );

  return (
    <div className="tickets">
      <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Search" />
      {error != null && <p className="error">{error}</p>}
      {visible.length === 0 ? (
        <p className="empty">No tickets match “{query}”.</p>
      ) : (
        <ol>
          {visible.map((ticket) => (
            <li key={ticket.id} onClick={() => onOpen(ticket.id)}>
              <strong>{ticket.title}</strong> <em>{ticket.priority}</em>
            </li>
          ))}
        </ol>
      )}
      <footer className="pagination">
        <button type="button" disabled={page === 0} onClick={() => setPage(0)}>
          First
        </button>
        <button type="button" disabled={page === 0} onClick={() => setPage(page - 1)}>
          Previous
        </button>
        <span className="pagination-label">
          Page {page + 1}
        </span>
        <button
          type="button"
          disabled={tickets.length < pageSize}
          onClick={() => setPage(page + 1)}
        >
          Next
        </button>
      </footer>
    </div>
  );
}
