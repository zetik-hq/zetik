import { docsLoader } from "@astrojs/starlight/loaders";
import { docsSchema } from "@astrojs/starlight/schema";
import { defineCollection } from "astro:content";
import { z } from "astro/zod";
import {
  isValidTemplateIdFormat,
  loadCanonicalTemplateIds,
} from "../scripts/template-catalog.mjs";

const ALLOWED_TEMPLATE_IDS = loadCanonicalTemplateIds();

export const collections = {
  docs: defineCollection({
    loader: docsLoader(),
    schema: docsSchema({
      extend: z.object({
        kind: z.enum(["how-to"]).optional(),
        templateId: z
          .string()
          .refine(
            (id) => isValidTemplateIdFormat(id) && ALLOWED_TEMPLATE_IDS.has(id),
            {
              message:
                "templateId must match an ID in templates-catalog/manifest.json",
            },
          )
          .optional(),
      }),
    }),
  }),
};
