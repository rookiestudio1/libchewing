/**
 * test-instant.c
 *
 * Copyright (c) 2026
 *      libchewing Core Team.
 *
 * See the file "COPYING" for information on usage and redistribution
 * of this file.
 */

/* 即時候選模式，使用真正的詞庫。 */

#ifdef HAVE_CONFIG_H
#    include <config.h>
#endif

#include <stdlib.h>
#include <string.h>

#include "chewing.h"
#include "testhelper.h"

/* 比較由程式庫配置的字串並釋放。 */
static void ok_string(char *actual, const char *expected)
{
    ok(actual && strcmp(actual, expected) == 0, "got '%s', expected '%s'", actual ? actual : "(null)", expected);
    chewing_free(actual);
}

static ChewingContext *new_instant(void)
{
    ChewingContext *ctx = chewing_new();

    chewing_config_set_int(ctx, "chewing.conversion_engine", FUZZY_CHEWING_CONVERSION_ENGINE);
    chewing_config_set_int(ctx, "chewing.instant_candidates", 1);
    chewing_config_set_int(ctx, "chewing.candidates_per_row", 1);
    return ctx;
}

void test_commit_sentence()
{
    ChewingContext *ctx = new_instant();

    start_testcase(ctx);

    ok(chewing_instant_Check(ctx) == 1, "instant mode shall be active");
    type_keystroke_by_string(ctx, "5eb");
    ok_string(chewing_instant_preedit_String(ctx), "ㄓ ㄍ ㄖ");
    ok(chewing_instant_cand_hasSentence(ctx) == 1, "the first page shall have the sentence");
    ok(chewing_instant_cand_Current(ctx) == 0, "the sentence shall be highlighted");
    ok_string(chewing_instant_cand_string_by_index(ctx, 0), "中國人");
    type_keystroke_by_string(ctx, "<E>");
    ok_commit_buffer(ctx, "中國人");
    ok_string(chewing_instant_preedit_String(ctx), "");

    chewing_delete(ctx);
}

void test_confirm_word()
{
    ChewingContext *ctx = new_instant();

    start_testcase(ctx);

    /* 明天下午 */
    type_keystroke_by_string(ctx, "au/ wu0 vu8j");
    ok_string(chewing_instant_cand_string_by_index(ctx, 0), "明天下午");
    ok_string(chewing_instant_cand_string_by_index(ctx, 1), "明天");
    type_keystroke_by_string(ctx, "<D>");
    ok(chewing_instant_cand_Current(ctx) == 1, "the first word shall be highlighted");
    type_keystroke_by_string(ctx, "<E>");
    ok_string(chewing_instant_preedit_String(ctx), "明天ㄒㄧㄚ ㄨ");
    ok(chewing_instant_preedit_confirmedLen(ctx) == (int) strlen("明天"), "the length shall be in bytes");
    ok_string(chewing_instant_final_String(ctx), "明天下午");
    type_keystroke_by_string(ctx, "<E>");
    ok_commit_buffer(ctx, "明天下午");

    chewing_delete(ctx);
}

void test_mixed_english()
{
    ChewingContext *ctx = new_instant();

    start_testcase(ctx);

    ok(chewing_instant_acceptsEnglish(ctx) == 1, "shifted letters shall be accepted");
    /* 今天meeting改期 */
    type_keystroke_by_string(ctx, "rup wu0 meeting e93fu");
    ok_string(chewing_instant_cand_string_by_index(ctx, 0), "今天meeting改期");
    type_keystroke_by_string(ctx, "<E>");
    ok_commit_buffer(ctx, "今天meeting改期");
    type_keystroke_by_string(ctx, "Claude<E>");
    ok_commit_buffer(ctx, "Claude");

    chewing_delete(ctx);
}

void test_symbol_menu_hides_candidates()
{
    ChewingContext *ctx = new_instant();

    start_testcase(ctx);

    type_keystroke_by_string(ctx, "5eb`");
    ok(chewing_instant_cand_Total(ctx) == 0, "candidates shall be hidden");
    ok(chewing_instant_cand_Current(ctx) == -1, "nothing shall be highlighted");
    ok(chewing_cand_TotalChoice(ctx) > 0, "the symbol menu shall be open");
    type_keystroke_by_string(ctx, "<EE>");
    ok_string(chewing_instant_cand_string_by_index(ctx, 0), "中國人");

    chewing_delete(ctx);
}

int main(int argc, char *argv[])
{
    putenv("CHEWING_PATH=" CHEWING_DATA_PREFIX);
    putenv("CHEWING_USER_PATH=" TEST_HASH_DIR);

    test_commit_sentence();
    test_confirm_word();
    test_mixed_english();
    test_symbol_menu_hides_candidates();

    return exit_status();
}
