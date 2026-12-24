import { useI18n } from "@zetik/ui";
import { RouteHero } from "../components/RouteHero.js";
import { LEGAL_DOCUMENTS, type LegalDocumentId } from "../legal/legal-content.js";
import { PORTAL_DICTIONARY } from "../portal-i18n.js";

const EMAIL_PATTERN = /([a-z]+@zetik\.io)/;

/** Turns the zetik.io addresses of a paragraph into mailto links. */
function LinkedText({ text }: { text: string }) {
  return text.split(EMAIL_PATTERN).map((part, index) =>
    EMAIL_PATTERN.test(part) ? (
      <a
        key={index}
        href={`mailto:${part}`}
        className="text-[var(--text-primary)] underline underline-offset-2"
      >
        {part}
      </a>
    ) : (
      part
    ),
  );
}

function LegalPage({ id }: { id: LegalDocumentId }) {
  const { locale } = useI18n(PORTAL_DICTIONARY);
  const doc = LEGAL_DOCUMENTS[id][locale];

  return (
    <div data-testid={`${id}-page`} className="flex flex-col gap-5">
      <RouteHero
        testId={`${id}-hero`}
        eyebrow={doc.eyebrow}
        title={doc.title}
        subtitle={doc.subtitle}
        meta={<span className="text-xs text-[var(--text-secondary)]">{doc.updated}</span>}
      />

      <div className="mx-auto flex w-full max-w-3xl flex-col gap-8 py-4 sm:py-6">
        {doc.sections.map((section) => (
          <section key={section.heading} className="flex flex-col gap-3">
            <h2 className="text-lg font-semibold tracking-tight text-[var(--text-primary)]">
              {section.heading}
            </h2>
            {section.paragraphs.map((paragraph) => (
              <p key={paragraph} className="text-sm leading-relaxed text-[var(--text-secondary)]">
                <LinkedText text={paragraph} />
              </p>
            ))}
            {section.items && (
              <ul className="flex list-disc flex-col gap-1.5 pl-5 text-sm leading-relaxed text-[var(--text-secondary)]">
                {section.items.map((item) => (
                  <li key={item}>{item}</li>
                ))}
              </ul>
            )}
          </section>
        ))}
      </div>
    </div>
  );
}

export function PrivacyPage() {
  return <LegalPage id="privacy" />;
}

export function TermsPage() {
  return <LegalPage id="terms" />;
}
