-- `mailer` module: messages are no longer held for an operator (#11 is not
-- planned). Nothing ever stored a message as `held`, so no row changes.
ALTER TABLE "mailer"."send_box" DROP CONSTRAINT "send_box_status_check";
ALTER TABLE "mailer"."send_box" ADD CONSTRAINT "send_box_status_check"
    CHECK ("status" IN ('queued', 'sent', 'failed', 'cancelled'));
