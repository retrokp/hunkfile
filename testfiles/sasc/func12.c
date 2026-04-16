/* this source file uses ISO-8859-1 encoding */

const int const_int_neg = -1234;
const char const_char_data[] = { 1, 2, 4, 8 };
int global_int = 1234;
char global_char = 123;
char *global_str = "abc";
char __chip global_chip_data[] = { 1, 2, 3, 0 };
char global_bss_any[11];
char __chip global_bss_chip[17];
char global_iso_едц = 12;

int func1(void)
{
    return 1;
}

int func2(void)
{
    return 2;
}

