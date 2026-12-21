export type SidebarItem =
  | {
      label: string;
      translations?: Record<string, string>;
      items: readonly SidebarItem[];
    }
  | {
      autogenerate: { directory: string };
    }
  | {
      slug: string;
    }
  | {
      link: string;
    };

export const sidebar: readonly SidebarItem[];
