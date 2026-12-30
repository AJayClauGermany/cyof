export class User {
  constructor(private name: string) {}
  label(): string { return this.name; }
  rename(to: string): void { this.name = to; }
}

class Base {
  protected log(): void {}
}

export class Client extends Base {
  private cache = new Map<string, User>();
  async load(id: number): Promise<User> {
    this.log();
    return this.#fresh(id);
  }
  #fresh(id: number): User { return new User(String(id)); }
}
