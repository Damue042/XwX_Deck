import { normalizeErrorMessage } from '../../shared/errors';

/** Shared error formatter with credential/URL redaction and HTTP status mapping. */
export function userErrorMessage(error: unknown): string {
  return normalizeErrorMessage(error);
}
