import { backend } from "../lib/backend";
import type { ReactNode } from "react";
import { openAndroidSoundCloudSearch } from "../lib/platform";
import { webUrl } from "../lib/setMetadata";
import { notifyError } from "../store/toasts";

export function SetWebLink({
  href,
  children,
  preferApp = false,
}: {
  href: string;
  children: ReactNode;
  preferApp?: boolean;
}) {
  return (
    <a
      href={href}
      target="_blank"
      rel="noreferrer"
      onClick={(event) => {
        event.preventDefault();
        const url = new URL(href);
        if (
          preferApp &&
          url.origin === "https://soundcloud.com" &&
          url.pathname === "/search/sounds"
        ) {
          const term = url.searchParams.get("q");
          if (term && openAndroidSoundCloudSearch(term)) return;
        }
        void backend
          .setOpenLink(href, preferApp)
          .catch(() => notifyError("Couldn't open the link."));
      }}
    >
      {children}
    </a>
  );
}

export function SetDescription({ text }: { text: string }) {
  return (
    <p className="sets-description">
      {text.split(/(https?:\/\/[^\s<>"']+)/g).map((part, index) => {
        const bare = part.replace(/[.,;!?\])]+$/, "");
        const href = index % 2 === 1 ? webUrl(bare) : undefined;
        return href ? (
          <span key={index}>
            <SetWebLink href={href}>{bare}</SetWebLink>
            {part.slice(bare.length)}
          </span>
        ) : (
          part
        );
      })}
    </p>
  );
}
