ALTER TABLE "mailer"."send_box" DROP CONSTRAINT "send_box_status_check";
ALTER TABLE "mailer"."send_box" ADD CONSTRAINT "send_box_status_check"
    CHECK ("status" IN ('queued', 'held', 'sent', 'failed', 'cancelled'));
