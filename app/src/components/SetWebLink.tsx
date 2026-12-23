import { backend } from "../lib/backend";
import type { ReactNode } from "react";
import { webUrl } from "../lib/setMetadata";
import { notifyError } from "../store/toasts";

export function SetWebLink({
  href,
  children,
}: {
  href: string;
  children: ReactNode;
}) {
  return (
    <a
      href={href}
      target="_blank"
      rel="noreferrer"
      onClick={(event) => {
        event.preventDefault();
        void backend
          .setOpenLink(href)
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
