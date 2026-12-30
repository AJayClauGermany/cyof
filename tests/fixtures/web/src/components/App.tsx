import { useState } from "react";
import type { User } from "../api";

interface Props { className?: string; users?: User[] }

function Row({ user }: { user: User }) {
  return <li>{user.label()}</li>;
}

/** The whole app. */
export function App({ users = [] }: Props) {
  const [n] = useState(0);
  return <ul className="page">{users.map((u) => <Row key={u.label()} user={u} />)}{n}</ul>;
}
